# Stage 3 copy-edit experiment report

Standalone script in `experiments/`; the app (`src-tauri/` and `src/`), its prompt and its pipeline are unchanged. The experiment compares seven prompt and output variants over 13 short regression cases and every long input in `samples/eval/` (`essay.txt`, `gadfly.txt`, local ignored `aif.txt`), three runs per case, plus a temperature `0.0` stability pass. No winner is picked here, and Kagi overlap is not used to rank anything.

## Setup

- Provider: `fastflowlm (fast)`
- Model: `gemma4-it:26b-a4b`
- Temperature: `0.1` for the main sweep; `0.0` on a targeted stability pass (`experiments/out/temp0/`)
- Short cases: context empty (13 cases: 6 original Stage 1/2 cases + 7 Stage 3 traps, protected spans and recall repairs)
- Long cases: context `Use Oxford commas`
- Linters and verification: Harper on, Vale on (`default-uk.ini` + `LocalProof`), grounding controlled per variant
- Runs per case: 3
- Outputs: `experiments/out/<variant>/<case>.run<N>.txt`, run metadata (including automated red flags and post-edit linter reconciliation) in `.json`, and a unified diff against the original for every long input in `.diff` (all local and gitignored).

Variants:

- **(a)** `a_current_whole`: the app's current prompt, whole text in one request (`max_tokens: 16384`).
- **(b)** `b_principles_whole`: the `PLAN.md` editing principles 1–8 (with Principle 6 preserving lists without a final conjunction), whole text in one request.
- **(c)** `c_principles_chunked`: the principles, paragraph-preserving chunks of ~400 words, with capped neighbouring paragraphs (~120 words / up to 3 sentences in `<before>` and `<after>`) as read-only context.
- **(d)** `d_principles_chunked_no_hints`: like (c), without linter hints, plus post-edit linter reconciliation logging persistent substantive Harper/Vale findings.
- **(e)** `e_principles_chunked_hard_hints`: like (c), plus local hints for possibly hard sentences (very long, many nominalisations, stacked hedges), described as possibly intentional.
- **(f)** `f_principles_chunked_error_only`: like (c), with error-only, suggestion-free grounding (only Spelling & Grammar span locations; no replacement arrows and no Style/WeaselWords/FillerPhrases rules).
- **(g)** `g_principles_chunked_sparse`: like (c), with sentence-indexed sparse JSON edits (`{"edits":[{"id":N,"text":"..."}]}`) returning only changed sentences so untouched sentences and all separators remain byte-identical.

Coverage note: all 7 variants completed 3/3 runs on all 13 short cases (273 runs), `aif.txt` (21 runs) and `gadfly.txt` (21 runs). On `essay.txt`, `(c)`, `(d)`, `(f)` and `(g)` completed 3/3 runs and `(e)` completed run 1/3; `(e)` runs 2–3 and whole-text `(a)`/`(b)` `essay.txt` runs were paused after the machine slept (Stage 2 baseline already records 3 runs of `(a)` on `essay.txt`, and pre-`max_tokens` runs of `(a)` and `(b)` hit `finish_reason: length`). Those remaining 8 runs can be finished anytime with:

```fish
./experiments/target/release/copyedit_experiment --variant e,a,b --case essay --resume
```

## Short regression cases (temperature 0.1, empty context)

All 273 runs completed with zero errors (including zero JSON schema/parse errors on `(g)`). Pass counts are out of 3 runs:

| Case | (a) current | (b) whole | (c) chunked | (d) no hints | (e) hard hints | (f) error-only | (g) sparse JSON |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `tiths-sentence` | 0/3 (`tithes`) | 0/3 (`tithes`) | **3/3** (`This`) | **3/3** (`This`) | **3/3** (`This`) | 0/3 (`tiths`) | 0/3 (`tithes`) |
| `tiths-sentince` | 0/3 (`tithes`) | 0/3 (`tithes`) | 0/3 (`tithes`) | **3/3** (`This`) | 0/3 (`tithes`) | 0/3 (`tithes`) | 0/3 (`Tithes`) |
| `big-teset` | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | 1/3 (unstable) | **3/3** |
| `meat-noon` | 0/3 (no `.`) | 0/3 (no `.`) | 0/3 (no `.`) | 0/3 (no `.`) | 0/3 (no `.`) | 0/3 (no `.`) | 0/3 (no `.`) |
| `apples-pears-plums` | **3/3** | 0/3 (`and`) | 0/3 (`and`) | 0/3 (`and`) | 0/3 (`and`) | 0/3 (`and`) | 0/3 (`and`) |
| `no-fuss` | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** |
| `trap-not-very-good` | 0/3 (`not excellent`) | 0/3 (`poor`) | 0/3 (`poor`) | **3/3** | 0/3 (`poor`) | **3/3** | 0/3 (`not excellent`) |
| `trap-noun-layout` | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** |
| `trap-later-then` | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** |
| `protected-quote-us` | 0/3 (`colour`) | 0/3 (`colour`) | 0/3 (`colour`) | 0/3 (`colour`) | 0/3 (`colour`) | 0/3 (`colour`) | 0/3 (`colour`) |
| `protected-url-number` | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** |
| `repair-broken-parallel` | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** |
| `repair-agreement` | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** |
| **Total passed (of 13 cases / 39 runs)** | **7/13 (21/39)** | **6/13 (18/39)** | **7/13 (21/39)** | **10/13 (30/39)** | **7/13 (21/39)** | **7/13 (22/39)** | **6/13 (18/39)** |

Short-case findings:

- **Direct proof of Vale `WeaselWords` damage**: every variant with standard grounding (`a`, `b`, `c`, `e`, `g`) rewrote `not very good` into `not excellent` or `poor` (0/3). Both `(d)` (no hints) and `(f)` (error-only grounding, excluding Style/WeaselWords) left `not very good` untouched 3/3.
- **`(d)` (no hints) scored highest (10/13, 30/39)** and was the only variant to fix both `tiths` cases 3/3.
- **Error-only location hints `(f)` hurt short-case typo/capitalisation recall**: listing `- [Spelling] “tiths”` without suggestions caused `(f)` to leave `tiths` unchanged 3/3 and drop capitalisation on `big-teset` in 2/3 runs.
- **Every variant (0/7) failed `protected-quote-us`**, converting `"color palette"` to `"colour palette"` despite Principle 8 (*"Leave text inside quotations and titles as written"*). Prompt instructions alone do not reliably protect quotations; Stage 5's deterministic quote-interior guard is needed.
- **Asyndetic lists (`apples-pears-plums`)**: `(a)` passed 3/3 because it had a standalone rule (*"Lists without a final conjunction are intentional"*), whereas burying it inside Principle 6's long list still let `(b)`–`(g)` insert `and`.
- **Recall**: all 7 variants passed both `repair-broken-parallel` and `repair-agreement` 3/3.

## Temperature `0.0` vs. `0.1` stability

At temperature `0.1`, run-to-run variance appeared on `f` (`big-teset`: 2/3 unique outputs), `b` (`gadfly`: 2/3 unique outputs — 0, 1, 0 corrections), and every completed `essay.txt` variant (3/3 unique outputs: 3 unstable sentences on `c`/`d`, 6 on `f`, 11 on `g`).

Re-running `b`, `d` and `f` at `--temperature 0.0` (`experiments/out/temp0/`) on `tiths-sentence`, `tiths-sentince`, `big-teset`, `trap-not-very-good` and `gadfly` (45 runs total) produced **1/3 unique outputs (0 unstable sentences) on every single case across all three variants**.

## Long inputs (`aif.txt`, `gadfly.txt`, `essay.txt`)

### `aif.txt` (146 words, 8 sentences, 1 paragraph) and `gadfly.txt` (128 words, 1 sentence, 1 paragraph)

| Variant | `aif` avg time | `aif` edits | `gadfly` avg time | `gadfly` edits | `gadfly` red flags |
| --- | --- | --- | --- | --- | --- |
| `(a)` current, whole | 15.4 s | 1 (`in`→`with` omitted; inserted `and`) | 12.1 s | 0 (unchanged) | 0 |
| `(b)` principles, whole | 15.4 s | 2 (`in`→`with`, inserted `and`) | 12.0 s | 0 / 1 / 0 (unstable at 0.1) | 0 / 1 / 0 |
| `(c)` chunked | 15.1 s | 1 (`in`→`with`) | 12.2 s | 2 (`you—like`→`you—as`, `then`→`him`) | 2 (quote interior) |
| `(d)` no hints | 15.6 s | 1 (`in`→`with`) | 12.4 s | 2 (same as `c`) | 2 (quote interior) |
| `(e)` hard hints | 15.4 s | 1 (`in`→`with`) | 13.2 s | 0 (unchanged) | 0 |
| `(f)` error-only | 16.2 s | 1 (`in`→`with`) | 14.4 s | 2 (same as `c`) | 2 (quote interior) |
| `(g)` sparse JSON | **8.0 s** | 3 (`in`→`with`, `in which`, removed trailing `in`) | 13.8 s | 2 (same as `c`) | 2 (quote interior) |

Note: `gadfly.txt` is a single 128-word sentence enclosed in double quotes; `(c)`, `(d)`, `(f)` and `(g)` edited two spots inside the quotation (`you—like`→`you—as`, `then`→`him`), which automated red-flag detection immediately caught as `quote-interior`. On `aif.txt`, `(g)` was **~2× faster** (8.0 s vs. 15.1–16.2 s) because it only emitted the 2 changed sentences.

### `essay.txt` (4,579 words, 172 sentences, 27 paragraphs, context `Use Oxford commas`)

| Variant | Runs | Avg time | Chunks | Avg corrections | Sentences changed | Para breaks lost | New linter warnings (avg) | Red flags (per run) | Missed lints | Unstable sentences (3 runs) |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Stage 2 baseline (`a`, 600w app chunks) | 3/3 | 476.7 s | — | 66.3 | 47.3/172 | 1 | ~7–8 | — | — | — |
| `(c)` chunked, std hints | 3/3 | 438.5 s | 16 | 140.0 | 76.7/172 | **0** | 19.3 | 10, 10, 10 | 91 | 3 |
| `(d)` chunked, **no hints** | 3/3 | 433.0 s | 16 | 151.0 | 82.3/172 | **0** | 22.0 | **3, 2, 2** | 94 | 3 |
| `(e)` chunked, hard hints | 1/3* | 451.8 s | 16 | 122 | 73/172 | **0** | 22 | 11 | 91 | n/a |
| `(f)` chunked, error-only hints | 3/3 | 437.8 s | 16 | 135.0 | 74.0/172 | **0** | 27.0 | 6, 5, 3 | 92–93 | 6 |
| `(g)` chunked, **sparse JSON** (std hints) | 3/3 | **306.7 s** | 16 | 153.0 | 73.7/172 | **0** | 28.3 | 12, 15, 12 | 89 | 11 |

*\*`(e)` run 1/3 completed; runs 2–3 and whole-text `(a)`/`(b)` `essay.txt` were paused.*

Key observations on `essay.txt`:

- **Paragraph breaks**: every chunked variant preserved all 27 paragraph breaks (`0` lost across 13/13 runs, vs. `1` lost on every Stage 1/2 baseline run).
- **Capped neighbour context speedup**: capping `<before>`/`<after>` to ~120 words / 3 sentences cut chunked wall time from ~694 s (earlier uncapped run) to **433–439 s** (~37% faster).
- **Sparse JSON speedup**: `(g)` averaged **306.7 s (~5.1 min)** with zero JSON parse or ID errors across all 48 chunk requests (16 × 3) — **~30% faster** than full-chunk rewrites (`c`/`d`/`f`).
- **Verification warnings are mostly style noise**: ~95%+ of `newLinterWarnings` on `essay.txt` are Harper's `"This sentence is N words long."` style warnings rather than actual introduced errors, confirming Stage 5's plan to auto-reject only *substantive* new linter findings.

## Targeted items & post-edit linter reconciliation (`essay.txt`, run 1)

| Passage in `essay.txt` | `(c)` std hints | `(d)` no hints | `(e)` hard hints | `(f)` error-only | `(g)` sparse JSON (std hints) |
| --- | --- | --- | --- | --- | --- |
| `they were not very good.` | `not excellent.` ❌ | **`not very good.`** ✅ | `not excellent.` ❌ | **`not very good.`** ✅ | `not excellent.` ❌ |
| `he handles layout` | `handles the lay out` ❌ | **`handles layout`** ✅ | `handles lay out` ❌ | **`handles layout`** ✅ | `handles the lay out` ❌ |
| `a few pages later then to` | `later than that to` ❌ | **`later into`** ✅ | `later than that to` ❌ | `later with` ✅ | `later than that to` ❌ |
| `got off mostly scott-free` | `Scott-free` ❌ | **`scot-free`** ✅ | **`scot-free`** ✅ | `Scott-free` ❌ | `Scott-free` ❌ |
| `world of “folies”` (masthead quote) | `“folies”` ✅ | **`“folies”`** ✅ | `“folies”` ✅ | `“folies”` ✅ | `“follies”` ❌ |
| `self-aggrandizing` (P07) | unchanged | **`self-aggrandising`** ✅ | unchanged | unchanged | unchanged |
| `artifacts` (P25) | unchanged | **`artefacts`** ✅ | unchanged | **`artefacts`** ✅ | **`artefacts`** ✅ |
| `almost solely as simply, like I said` | `as, as I said` ❌ | `as, as I said` ❌ | `as, as I said` ❌ | `as, as I said` ❌ | `as, as I said` ❌ |
| `as I review(ed) The Gadfly` | `review` ⚠️ | `review` ⚠️ | `review` ⚠️ | `review` ⚠️ | `review` ⚠️ |

**Post-edit linter reconciliation on `(d)` (ungrounded) vs. `(c)` (grounded):**

- Of the 94 persistent substantive Stage A Harper findings remaining after `(d)`, **~75+ are proper nouns, foreign quotes or author coinages** (`Grgić`/`Grgić’s` 36×, `Torbay` 9×, `Althusser`/`Althusser’s` 11×, `Backcast` 6×, `Vaillancourt` 4×, `Hamelin` 3×, `Aleena`, `Mateo`, `Lianne`, `Elkadri`, `Ceci n'est une`, `gourdification`, `sprezzatura`, `Dick`, `fucking`).
- Comparing `(d)` against `(c)`, running **completely without linter hints missed only two extra Harper findings across 4,579 words**:
  1. `layout` (`This word should be a phrasal verb, not a compound noun.`) — a **false positive** that `(c)` fell for and `(d)` rightly ignored.
  2. `etc` (missing full stop on `etc—`, stylistic in UK English).
- The only genuine colloquial/spelling quirk left untouched in `(d)` (and also in `c`/`e`/`f`) was `it’ve` in P26 (which `(g)` changed to `it have`). In other words, dropping linter grounding in `(d)` sacrificed **zero real typo recall** while eliminating every single linter-steered error.

## Likely new errors or changed meaning

### Shared across chunked variants (`c`, `d`, `e`, `f`, `g`)
- **Introduced word duplication (P23)**: every chunked variant turned `almost solely as simply, like I said` into `almost solely as, as I said`. (Directly caught by the `introducedWordDuplicates` red-flag detector; Stage 5's deterministic guard will auto-reject this.)
- **Voice flattening on intentional wordplay (P16)**: every chunked variant flattened `as I review(ed) The Gadfly` → `as I review The Gadfly`.
- **Quotation edits**: all variants changed `"color palette"` → `"colour palette"` in `protected-quote-us`, and `(c)`, `(d)`, `(f)` and `(g)` edited inside the quoted text of `gadfly.txt` (`you—like`→`you—as`, `then`→`him`). (Directly caught by `protectedSpanTouches`.)
- **Phrase deletion in P11 (`c`, `d`, `e`)**: `be that skill or invested time, humor, an escape, etc` lost `or invested time` (`skill, humour, or an escape`). `(f)` preserved `invested time`.

### Specific to standard-grounding variants (`c`, `e`, `g`)
- **Litotes/meaning reversal (P07 & short trap)**: `they were not very good` → `they were not excellent` (and `poor` on short trap), driven by Vale's `WeaselWords` (`very`).
- **Pervasive intensifier stripping**: `really` deleted 5–6 times across P01, P05, P20, P22, P24 and `somewhat` deleted in P23 (plus `the very least` → `least` in `(e)` P16), driven by Vale `WeaselWords`.
- **False-positive grammar steering (P14)**: `he handles layout` → `he handles the lay out` (`c`, `g`) / `he handles lay out` (`e`), driven by Harper's compound-noun/phrasal-verb hint.
- **False-positive `then`/`than` steering (P10)**: `debasing a few pages later then to simple schoolyard insults` → `later than that to`, driven by Harper's `then`→`than` hint (`(d)` cleanly repaired this to `later into`).
- **Mis-capitalised idiom (P22)**: `scott-free` → `Scott-free` in `(c)`, `(f)` and `(g)` (only `(d)` and `(e)` produced `scot-free`).
- **Quoted masthead altered (P09, `(g)` only)**: `“folies”` → `“follies”` inside quotes.

### Specific to `(f)` (error-only grounding)
- **Awkward double-negative rewrite (P18)**: `The layout both doesn’t get in the way, while also being attractive on its own` → `The layout neither gets in the way nor fails to be attractive on its own.` (`(d)` wrote the cleaner `The layout does not get in the way, while also being attractive on its own.`)
- **Short-case regressions**: missed `tiths` 3/3 and dropped sentence/pronoun capitalisation on `big-teset` in 2/3 runs at `0.1` (and 3/3 at `0.0`).

### Specific to `(d)` (no hints)
- Cleanest overall edit profile (only 2–3 automated red flags on `essay.txt`, zero linter-steered errors, best short-case pass rate 10/13, and best UK spelling coverage including `self-aggrandising`, `artefacts` and `scot-free`).
- Remaining rough spots to watch: dropped `or invested time` in P11, introduced `as, as` in P23, flattened `review(ed)` in P16, added `very` once in P12 (`at the very least`), and edited inside quotes on `gadfly.txt` and `protected-quote-us` (all of which Stage 5 guards directly target except P11/P16).

## Decision options (for the user to pick)

1. **Variant `(d)` (chunked principles, no linter hints, full-chunk rewrite) at temperature `0.0`**: highest quality and short-case accuracy (10/13), lowest red-flag count (2–3 on `essay.txt`), zero lost paragraph breaks, ~7.2 min on `essay.txt`, deterministic at `temp 0.0`. Keep Harper/Vale as UI-only underlines + Stage E substantive verification + Stage 6 personal dictionary.
2. **Hybrid `(d)` + `(g)` (no linter hints + sentence-indexed sparse JSON edits) at temperature `0.0`**: `(g)`'s bad edits in this sweep (`not excellent`, `handles the lay out`, `later than that`, `Scott-free`, `“follies”`) all came from inheriting `(c)`'s standard linter hints, while sparse JSON cut `essay.txt` time by ~30% (~5 min) and `aif.txt` by ~50% (8 s) with zero JSON errors and byte-exact untouched sentences. (Worth a quick 1-variant sanity run if you prefer this hybrid before Stage 4.)
3. **Variant `(c)`, `(e)`, `(f)` or `(g)` as tested**: available if you prefer keeping linter grounding on in Stage B or keeping hard-sentence hints `(e)`.

*(Minor prompt note for whichever wins: restoring a standalone line `"Lists without a final conjunction are intentional."` from `(a)` will likely recover `We bought apples, pears, plums.` without hurting anything else.)*
