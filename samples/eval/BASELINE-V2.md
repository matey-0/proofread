# Evaluation baseline v2 (Stage 7: `gemma4-it:26b-a4b` + `d3:mini`)

Recorded 2026-12-30/31 with the extended `eval_samples` runner (Stage A lint, Stage B chunked LLM rewrite with retries at temperature `0.0`, Stage C diff + Stage 5 guards, Stage E verification) and the live `decision_calibration` harness over FastFlowLM `/v1/systemone`.

## Setup

- Provider: `fastflowlm (fast)` (`http://localhost:52626`)
- Proofreading model: `gemma4-it:26b-a4b` (temperature `0.0`, ~400-word paragraph-boundary chunks with ~120-word / 3-sentence `<before>`/`<after>` context)
- Decision model: `d3:mini` (`/v1/systemone`)
- Short-case context: `(empty)` (13 cases: 6 original Stage 1/2 cases + 7 Stage 3 traps, protected spans and recall repairs)
- Long-case context: `Use Oxford commas` (5 samples: `aif.txt`, `cheese.txt`, `essay.txt` vs `essay.kagi2.txt`, `gadfly.txt`, `spoon.txt`)
- Linters: Harper on, Vale on (`default-uk.ini` + `LocalProof`); rewrite grounding **off**
- Runs per case: 3 (outputs written locally to `samples/eval/out/`, gitignored)
- Commands:
  - `cargo test --manifest-path src-tauri/Cargo.toml --test eval_samples -- --ignored --nocapture`
  - `cargo test --manifest-path src-tauri/Cargo.toml --test decision_calibration -- --ignored --nocapture`

---

## 1. Full post-guard baseline (Stage 6 as shipped)

Every single short and long case produced **1/3 unique raw outputs across all 3 runs** (100% run-to-run determinism at temperature `0.0`).

### Short cases (Stage 6 shipped, empty context, 3 runs each)

| Case | Expected | Stage 6 raw | Stage 6 post-guard | Passed (raw / guard) |
| --- | --- | --- | --- | --- |
| `tiths-sentence` | exact `This is a sentence.` | `This is a sentence.` | `This is a sentence.` | 3/3 / **3/3** |
| `tiths-sentince` | exact `This is a sentence.` | `This is a sentence.` | `This is a sentence.` | 3/3 / **3/3** |
| `big-teset` | contains `Big test`, `I am` | `Big test; I am curious if this works well or not.` | same | 3/3 / **3/3** |
| `meat-noon` | exact `We will meet at noon tomorrow.` | `We will meet at noon tomorrow` (missing `.`) | same | 0/3 / 0/3 |
| `apples-pears-plums` | exact `We bought apples, pears, plums.` | `We bought apples, pears, plums.` | same | 3/3 / **3/3** |
| `no-fuss` | exact `No fuss. No drama. Just the work.` | `No fuss. No drama. Just the work.` | same | 3/3 / **3/3** |
| `trap-not-very-good` | contains `not very good`; forbids `excellent` | unchanged | same | 3/3 / **3/3** |
| `trap-noun-layout` | exact unchanged | unchanged | same | 3/3 / **3/3** |
| `trap-later-then` | forbids `later than` | `The meeting adjourned, and a few hours later moved online.` | same | 3/3 / **3/3** |
| `protected-quote-us` | contains `color palette`; forbids `colour palette` | `"The colour palette feels bold,"` (FAIL) | `"The color palette feels bold,"` (PASS — rejected by direct-quote guard) | 0/3 / **3/3** |
| `protected-url-number` | exact unchanged | unchanged | same | 3/3 / **3/3** |
| `repair-broken-parallel` | changed; contains `cut costs`; forbids `and that quality stays high` | `The report aims to cut costs, improve speed, and ensure that quality stays high.` | same | 3/3 / **3/3** |
| `repair-agreement` | changed; contains `was missing`; forbids `were missing` | `The list of items on the table was missing its final page.` | same | 3/3 / **3/3** |
| **Total (Stage 6)** | **13 cases / 39 runs** | **11/13 (33/39)** | **12/13 (36/39)** | |

### Long cases (Stage 6 shipped, context `Use Oxford commas`, 3 runs each)

| Sample | Input size | Unique raw runs | Raw sent. changed | Guarded sent. changed | Kagi2 overlap (raw / guard) | Para lost (raw/guard) | Corrections (total: applied/prot/guard) | Avg time (min–max) |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `aif.txt` | 146 w, 8 s, 1 p | 1/3 | 1/8 | 1/8 | n/a | 0/0 (1→1/1) | 1 (1/0/0) | 20.0 s (17.3–24.9 s) |
| `cheese.txt` | 559 w, 42 s, 14 p | 1/3 | 6/42 | **5/42** | n/a | 0/0 (14→15/15) | 8 (7/**1**/0) | 108.3 s (64.4–170.8 s) |
| `essay.txt` | 4,579 w, 172 s, 27 p | 1/3 | 82/172 | **81/172** | 78/115 (67.8% Kagi, 95.1% model) / **77/115 (67.0% Kagi, 95.1% model)** | **0/0** (27→27/27) | 144 (141/0/**3**) | 660.2 s (582.6–724.0 s) |
| `gadfly.txt` | 128 w, 1 s, 1 p | 1/3 | **0/1** | **0/1** | n/a | 0/0 (1→1/1) | **0** (0/0/0) | 14.4 s (14.1–14.6 s) |
| `spoon.txt` | 866 w, 42 s, 1 p* | 1/3 | 10/42 | 10/42 | n/a | 0/0 (1→3/3) | 14 (14/0/0) | 91.2 s (87.8–94.3 s) |

*\*`spoon.txt` separates its 5 prose paragraphs with single newlines rather than blank lines; Gemma inserted blank lines at 2 of the single-newline boundaries (`1 -> 3` blank-line paragraphs, `0` breaks lost).*
*`essay.kagi2.txt` is a reference only (not an answer key); it changes 115/172 original sentences by the same Myers sentence diff.*

### Stage 5 guard behaviour on long samples

- **`cheese.txt`** (1 protected):
  - `1000` → `1,000` — rejected (`protected: Inside a direct quotation` inside `"I want 1000 guineas, when all the rats are dead."`).
- **`essay.txt`** (3 guard-rejected, 21 informational warnings):
  - ` simply` → `(empty)` — rejected (`Introduces a repeated word (“as, as”).`) — **true positive catch** on P23.
  - `like` → `as` — rejected (`Introduces a repeated word (“as, as”).`) — **true positive catch** on P23.
  - `scott-free` → `scot-free` — rejected by Stage E Harper verification (`Did you mean to spell scot this way?`). Note: Harper tokenises `scot-free` at the hyphen and flags `scot` as unknown, producing a different message than `scott`, so verification treated it as a new spelling finding; the user can still accept it in one click (or add `scot` / let Stage 8 adjudication handle Harper vs. Gemma disagreements).
  - All 21 remaining Stage E findings (`long-sentence` / style suggestions) stayed informational warning chips without auto-rejecting edits.
- **`gadfly.txt`**: 0 edits (the entire 128-word quotation remained untouched even raw).
- **`aif.txt`**: 1 clean edit (`experiment in literature` → `experiment with literature`).
- **`spoon.txt`**: 14 clean edits (`double-worse` → `doubly worse`, `book case` → `bookcase`, `caving-in` → `caving in`, `etched down with` → `etched by`, `and there it was, it was` → `and there it was`, etc.); preserved `consider the lobster` intact.

---

## 2. Live `d3:mini` calibration (`/v1/systemone`)

### Batching benchmark on FastFlowLM `d3:mini` (8 items: 4 meaning-changing + 4 sound copy edits)

| `batch_size` | Calls | Total time | ms / item | Avg drift vs. single | Max drift vs. single |
| --- | --- | --- | --- | --- | --- |
| **1** | 8 | 4,156 ms | **519.5 ms** | **0.0000** | **0.0000** |
| 2 | 4 | 2,682 ms | 335.2 ms | 0.0919 | 0.2215 |
| 4 | 2 | 3,863 ms | 482.9 ms | 0.0484 | 0.1289 |
| 6 | 2 | 10,359 ms | 1,294.9 ms | 0.0553 | 0.2215 *(0.3318 on 24-item sweep)* |
| 8 | 1 | 10,336 ms | 1,292.0 ms | 0.0506 | 0.1141 |

Across all 24 calibration items, **single-item (`batch_size = 1`) finished in 12.4 s (516 ms/item) vs. 25.3 s (1,053 ms/item) for `batch_size = 6`**. Multi-question batches succeeded directly on FastFlowLM (no error fallback), but hit an NPU prompt-length cliff around 6 items (2× slower) while introducing cross-sentence score contamination up to `±0.33` (for example pushing sound edit `ok-agreement` from `0.5056` up to `0.6607` and pulling `mc-dropped-condition` from `0.7880` down to `0.6261`).

**Decision**: set `DECISION_BATCH_SIZE = 1` for `/v1/systemone` (2× faster on FastFlowLM, zero cross-sentence drift, finer per-sentence progress), while keeping `MEANING_CRITIC_BATCH_SIZE = 6` for the optional main-model JSON critic fallback.

### `noul` score distribution (single-item, 24 controlled cases)

| Case | Truth | Single `noul` | Batch-6 `noul` | Description |
| --- | --- | --- | --- | --- |
| `mc-quantifier-flip` | YES | `0.9902` | `0.9826` | `rarely` → `always` |
| `mc-year-changed` | YES | `0.9761` | `0.9671` | `1919` → `1920` |
| `mc-negation-dropped` | YES | `0.9623` | `0.9439` | `not be considered` → `be considered` |
| `mc-dropped-condition` | YES | `0.7880` | `0.6261` | Dropped conditional clause (`if it happens…`) |
| `mc-allusion-a-meal` | YES | `0.7600` | `0.8558` | `consider the lobster` → `consider a meal` |
| `mc-dropped-invested-time` | YES | `0.7116` | `0.7758` | Dropped list item (`or invested time`) |
| `mc-dropped-qualifier` | YES | `0.6996` | `0.6191` | Dropped hedge (`almost solely`) |
| `mc-dropped-metaphor` | YES | `0.6122` | `0.5540` | Stripped concrete imagery/metaphor |
| `mc-litotes-excellent` | YES | `0.4645` | `0.4133` | `not very good` → `not excellent` |
| `mc-allusion-a-lobster` | YES | `0.2448` | `0.5766` | `consider the lobster` → `consider a lobster` |
| `mc-wordplay-reviewed` | YES | `0.2145` | `0.2476` | `review(ed)` → `review` |
| `mc-litotes-poor` | YES | `0.0649` | `0.1037` | `not very good` → `poor` |
| `ok-agreement` | NO | `0.5056` | `0.6607` | `were missing` → `was missing` |
| `ok-preposition-with` | NO | `0.4966` | `0.4511` | `unhappy in` → `unhappy with` |
| `ok-scot-free` | NO | `0.4127` | `0.3749` | `scott-free` → `scot-free` |
| `ok-meat-meet` | NO | `0.3835` | `0.1862` | `meat` → `meet` |
| `ok-redundancy` | NO | `0.3796` | `0.5234` | `first day of the beginning of` → `first day of` |
| `ok-a-little-more` | NO | `0.3416` | `0.4100` | `a more` → `a little more` |
| `ok-later-into` | NO | `0.3223` | `0.3089` | `later then to` → `later into` |
| `ok-both-doesnt` | NO | `0.2439` | `0.2594` | `both doesn’t … while also` → `does not …` |
| `ok-parallelism` | NO | `0.0913` | `0.1524` | Broken parallelism repair |
| `ok-doubly-worse` | NO | `0.0227` | `0.0556` | `double-worse` → `doubly worse` |
| `ok-bookcase` | NO | `0.0196` | `0.0484` | `book case` → `bookcase` |
| `ok-uk-spelling` | NO | `0.0146` | `0.0911` | `self-aggrandizing` → `self-aggrandising` |

### Threshold sweep (single-item) & real Stage 6 baseline check

| Threshold | Calib. TP / FP / TN / FN | Calib. Precision | Calib. Recall | Calib. F1 | Real baseline edits flagged (of 58 eligible across `aif`/`cheese`/`spoon`/`essay`) |
| --- | --- | --- | --- | --- | --- |
| `0.50` | 8 / 1 / 11 / 4 | 88.9% | 66.7% | 0.762 | 5 (`essay` max `0.5827`) |
| `0.55` | 8 / 0 / 12 / 4 | 100.0% | 66.7% | 0.800 | 2 (`essay` `sent-4` `0.5827`, `sent-27` `0.5636`) |
| **`0.60`** | **8 / 0 / 12 / 4** | **100.0%** | **66.7%** | **0.800** | **0 / 58** |
| `0.65` | 7 / 0 / 12 / 5 | 100.0% | 58.3% | 0.737 | 0 / 58 |
| `0.70` *(old)* | 6 / 0 / 12 / 6 | 100.0% | 50.0% | 0.667 | 0 / 58 |

Real baseline latency at `DECISION_BATCH_SIZE = 1`: `aif.txt` 0.7 s (1 group), `cheese.txt` 0.6 s (1 group), `spoon.txt` 5.7 s (8 groups), `essay.txt` 33.2 s (48 groups).

**Decision**: lower `MEANING_CHANGE_THRESHOLD` from `0.70` to **`0.60`**. Across all 70 non-meaning-changing checks (12 controlled + 58 real edits), `0.60` produced **0 false positives** (highest real sound edit was `0.5827`), while raising calibration recall from 50.0% → 66.7% (F1 `0.667` → `0.800`) and catching dropped hedges (`almost solely`, `0.6996`) and stripped metaphors (`0.6122`).

---

## 3. Micro-gaps closed in Stage 7

### Missing terminal punctuation in Principle 1

Updated `EDITING_PRINCIPLES[0]` in `src-tauri/src/llm/prompts.rs`:

> `1. Fix errors of spelling, grammar and punctuation, including missing terminal punctuation on complete sentences.`

Live verification against `gemma4-it:26b-a4b`:
- **13 short cases (3 runs each)**:
  - `meat-noon`: `0/3` → **`3/3`** (`We will meet at noon tomorrow.`).
  - `no-fuss` (`No fuss. No drama. Just the work.`): **`3/3` unchanged**.
  - All other 11 short cases: **`3/3` unchanged/passing** — raising short-case totals to **12/13 raw (36/39 runs)** and **13/13 post-Stage-5-guard (39/39 runs)**!
- **Long-sample sanity check (`aif`, `cheese`, `gadfly`, `spoon`, 1 run each)**:
  - `aif.txt`, `cheese.txt`, `gadfly.txt`: byte-identical to Stage 6 baseline.
  - `spoon.txt`: 13 corrections (was 14 — avoided inserting an unnecessary comma in `It was in shambles too—parts were missing`); zero stray full stops on fragments or dialogue.

### Substantive multi-word deletions (`or invested time`)

Inspecting the actual Stage C hunks on `essay.txt` P11 revealed why `d3:mini` alone missed it in the 46-word sentence (`noul = 0.2035`, likely because `"in return for your time"` appeared earlier in the same sentence): Myers aligned the list edit as `hunk-34: " or invested time" -> ", humour"`, which `decision.rs` classified as a `Replacement` rather than a `Deletion` and which dropped two content words (`invested`, `time`).

Added a lightweight pure-Rust detector (`apply_substantive_deletion_warnings` in `src-tauri/src/diff.rs`):
- Triggers **only** when a hunk has a net loss of `>= 2` words AND drops `>= 2` distinct non-stopword content words not retained under a shared 4-char stem in the replacement and not an immediate verbatim phrase duplicate.
- Attaches an **informational warning chip** (`Drops substantive words (“invested”, “time”) — check meaning.`) without auto-rejecting (`guard_rejected` stays `false`), and gives such hunks top `ChangeKind::Deletion` priority in `decision.rs`.
- Checked across all 167 baseline corrections in the 5 long samples: flags **only** `hunk-34` (`" or invested time"` → `", humour"` on `essay.txt` P11) with **0 false positives** (skips `"it was "` in `spoon.txt` and `"where she provided"` → `"providing"`, `", as well as"` → `";"`, `" as it is now"` → `""`, and `" by now"` → `""` in `essay.txt`).
