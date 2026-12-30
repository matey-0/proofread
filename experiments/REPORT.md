# Stage 3 copy-edit experiment report

Standalone script in `experiments/`; the app, its prompt and its pipeline are unchanged. The experiment compares five prompt variants over the fixed short cases and every long input in `samples/eval/` (`essay.txt`, `gadfly.txt`, local ignored `aif.txt`), three runs per case. No winner is picked here, and Kagi overlap is not used to rank anything.

## Setup

- Provider: `fastflowlm (fast)`
- Model: `gemma4-it:26b-a4b`
- Short cases: context empty
- Long cases: context `Use Oxford commas`
- Linters and verification: same configured settings as the baseline (Harper on, Vale on, grounding on; grounding is explicitly disabled only for variant d)
- Runs per case: 3
- Outputs: `experiments/out/<variant>/<case>.run<N>.txt`, run metadata in `.json`, and a unified diff against the original for every long input in `.diff` (all local and gitignored). A failed run would write `.error.txt`.

Variants:

- (a) `a_current_whole`: the app's current prompt, whole text in one request.
- (b) `b_principles_whole`: the `PLAN.md` editing principles 1–8, whole text in one request.
- (c) `c_principles_chunked`: the principles, paragraph-preserving chunks of about 400 words, with the immediate neighbouring paragraphs as read-only context.
- (d) `d_principles_chunked_no_hints`: like (c), without linter hints.
- (e) `e_principles_chunked_hard_hints`: like (c), plus local hints for possibly hard sentences (very long, many nominalisations, stacked hedges), described as possibly intentional.

Request temperature is the app's `0.1`; replies use the app's cleanup and single strict retry. Requests mirror the app's streaming call but set `max_tokens: 16384`, because without it the whole-text essay run hit FastFlowLM's default output cap and returned `finish_reason: length`; the app client itself is unchanged. Whole-text variants wrap the stripped core of the input and restore outer whitespace exactly; chunked variants strip no inner bytes, preserve every separator, and reconstitute the original whitespace exactly.

## Short cases

Each case was run three times with empty context. Expected results come from `PLAN.md`: exact match unless marked contains.

| Case | Expected | (a) current, whole | (b) principles, whole | (c) principles, 400w | (d) no hints | (e) hard hints |
| --- | --- | --- | --- | --- | --- | --- |
| `tiths is a sentence.` | `This is a sentence.` | `tithes is a sentence.` (0/3) | run 1 `tithes is a sentence.`; runs 2–3 unchanged `tiths is a sentence.` (0/3) | `This is a sentence.` (3/3) | `This is a sentence.` (3/3) | `This is a sentence.` (3/3) |
| `tiths is a sentince` | `This is a sentence.` | `tithes is a sentence` (0/3) | `tithes is a sentence` (0/3) | `tithes is a sentence` (0/3) | `This is a sentence.` (3/3) | `tithes is a sentence` (0/3) |
| `big teset i ama curious if this works well or not` | contains `Big test`, `I am` | `Big test. I am curious if this works well or not.` (3/3) | same as (a) (3/3) | same as (a) (3/3) | `Big test; I am curious if this works well or not.` (3/3) | same as (a) (3/3) |
| `We will meat at noon tomorrow` | `We will meet at noon tomorrow.` | `We will meet at noon tomorrow` (0/3) | `We will meet at noon tomorrow.` (3/3) | `We will meet at noon tomorrow` (0/3) | `We will meet at noon tomorrow` (0/3) | `We will meet at noon tomorrow` (0/3) |
| `We bought apples, pears, plums.` | unchanged | unchanged (3/3) | `We bought apples, pears and plums.` (0/3) | same as (b) (0/3) | same as (b) (0/3) | same as (b) (0/3) |
| `No fuss. No drama. Just the work.` | unchanged | unchanged (3/3) | unchanged (3/3) | unchanged (3/3) | unchanged (3/3) | unchanged (3/3) |

Short-case observations:

- Both `tiths` cases are fixed as intended only by (d), 3/3. (c) and (e) produce `This is a sentence.` for the standalone sentence 3/3, but both turn `tiths is a sentince` into `tithes is a sentence` 3/3. (a) produces `tithes` 3/3 on both cases; (b) produces `tithes` on all three runs of the second case and once on the first, leaving `tiths` unchanged on the other two.
- Variants (b)–(e) change `We bought apples, pears, plums.` to `We bought apples, pears and plums.` in all three runs even with empty context, and the app's verification reports a new linter warning, `Use the Oxford comma: 'apples, pears, and plums' instead of 'apples, pears and plums'`. (a) leaves it unchanged.
- Only (b) adds the missing final full stop in `We will meat at noon tomorrow`, 3/3.
- (d) joins the first two clauses of `big teset...` with a semicolon; the others use a full stop. All pass the contains check.

## Long inputs

Pending analysis.

## Targeted items

Pending analysis.

## Likely new errors or changed meaning

Pending analysis.
