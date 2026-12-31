# Stage 10: Pass 2 verification benchmark (`gemma4-it:26b-a4b` + `d3:mini` + LanguageTool 6.8)

Recorded 2026-12-31 using `experiments/src/stage10_pass2.rs` against the live local stack:

- Proofreading model: `gemma4-it:26b-a4b` on FastFlowLM (`http://localhost:52626`, temperature `0.0`)
- Decision / adjudication model: `d3:mini` (`/v1/systemone`)
- Linters: Harper (`en-GB`), Vale (`default-uk.ini` + `LocalProof`), self-hosted LanguageTool 6.8 with 15 GB English n-grams (`http://127.0.0.1:8010`)
- Short cases: 16 cases (13 Stage 7 short cases + 3 new Stage 10 regression cases: `context-before-tithes`, `context-after-tithes`, `context-after-breaks`)
- Long cases: all 5 samples (`aif.txt`, `gadfly.txt`, `cheese.txt`, `spoon.txt`, `essay.txt` vs `essay.kagi2.txt`), seeded from the Stage 7 deterministic Pass 1 outputs (`samples/eval/out/stage7-p1-long/` and `samples/eval/out/stage7-long/`)

---

## Strategies evaluated

1. **Option A (`opt_a`) — Full auditor pass (`reasoning_effort: "none"`)**: sends `<original>` + `<draft>` + post-Pass-1 linter/guard notes for every chunk.
2. **Option B-para (`opt_b_fast`) — Targeted paragraph repair (`reasoning_effort: "none"`)**: repairs only paragraphs with residual substantive linter errors, Stage 5 guards, substantive deletion warnings, `d3:mini` flags, or heavy edits.
3. **Option B-think (`opt_b_think`) & Option C (`opt_c_hybrid`) — Thinking pass (`reasoning_effort: "low"`)**: enables Gemma 4 26B's thinking channel on flagged short texts / high-severity paragraphs.
4. **Option B-sent (`opt_b_sent`, WINNER) — High-signal sentence-scoped targeted repair (`reasoning_effort: "none"`)**: repairs **only** the specific `SentenceGroup`s flagged by verified post-Pass-1 signals (Stage 5 `guard_rejected`, `Drops substantive words` warnings, or `d3:mini` meaning-change `optional` flags), supplying up to 2 surrounding sentences of `<before>`/`<after>` read-only context and splicing repaired sentences cleanly over `original` alongside untouched Pass 1 hunks.

---

## 1. Short cases (16 cases, empty context)

| Case | Pass 1 (guarded) | `opt_a` (Full auditor) | `opt_b_fast` (Targeted, no-think) | `opt_b_think` (Targeted, think) | `opt_c_hybrid` (Hybrid) |
| --- | --- | --- | --- | --- | --- |
| 13 Stage 7 short cases | **13/13** (1.5–3.2 s) | 13/13 (1.5–3.1 s, 13 calls) | 13/13 (0–1.9 s, 2 calls) | 13/13 (15.6–**74.2 s**, 2 calls) | 13/13 (15.0–**33.8 s**, 2 calls) |
| `context-before-tithes` | **PASS** (2.6 s) | PASS (2.5 s, 1 call) | PASS (0.0 s, 0 calls) | PASS (0.0 s, 0 calls) | PASS (0.0 s, 0 calls) |
| `context-after-breaks` | **PASS** (3.8 s) | PASS (2.9 s, 1 call) | PASS (0.1 s, 0 calls) | — | — |
| `context-after-tithes` | FAIL (`Tithes is a sentinel.`) | FAIL (`Tithes is a sentinel.`, 2.6 s) | FAIL (`Tithes is a sentinel.`, 2.5 s) | FAIL (`This is a sentinel.`, **60.8 s**) | **ERROR** (`finish_reason: length` at 2,048 tokens, **~130 s**) |

### Why Gemma 4 26B `reasoning_effort: "low"` is rejected for Pass 2

Live probes on FastFlowLM (`gemma4-it:26b-a4b`) showed that enabling thinking (`reasoning_effort: "low"`, tested at both `temperature: 0.0` and `0.6`) triggers protracted self-doubt repetition loops (`512–2,048` reasoning tokens = **35–130 s per single short sentence** at ~15 tok/s):

- `big-teset` (11 words) took **74.2 s** in `opt_b_think`.
- `context-after-tithes` (18 words) took **60.8 s** and still emitted `"This is a sentinel."` in `opt_b_think`, and hit `finish_reason: length` truncation at 2,048 tokens (~130 s) in `opt_c_hybrid`.

Enabling `reasoning_effort: "low"` in Thorough mode would cause multi-minute stalls and truncation failures without reliably solving lookahead double-typos.

---

## 2. Long samples (all 5 files, context `Use Oxford commas`)

| Sample | Variant | Sent. changed | Kagi2 overlap | Para lost | Corrections (applied / prot / guard) | Pass 2 time | LLM calls | Delta vs Pass 1 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `aif.txt` | Pass 1 (guarded) | 1/8 | n/a | 0 | 1 (1/0/0) | — | — | baseline |
| `aif.txt` | `opt_a` (Full auditor) | 2/8 | n/a | 0 | 3 (2/0/1) | 16.9 s | 1 | **1 sent (regression: inserted `"and "` in asyndetic list)** |
| `aif.txt` | **`opt_b_sent` (Winner)** | **1/8** | n/a | **0** | **1 (1/0/0)** | **0.2 s** | **0** | **0 sent** |
| `gadfly.txt` | Pass 1 (guarded) | 0/1 | n/a | 0 | 0 (0/0/0) | — | — | baseline |
| `gadfly.txt` | `opt_a` (Full auditor) | 0/1 | n/a | 0 | 1 (1/0/0) | 13.5 s | 1 | **regression: dropped `"\n"`** |
| `gadfly.txt` | **`opt_b_sent` (Winner)** | **0/1** | n/a | **0** | **0 (0/0/0)** | **0.2 s** | **0** | **0 sent** |
| `cheese.txt` | Pass 1 (guarded) | 5/42 | n/a | 0 | 8 (7/1/0) | — | — | baseline |
| `cheese.txt` | `opt_a` / `opt_b_fast` | 5/42 | n/a | 0 | 8 (7/0/1) | 59.8 s | 1 | 0 sent (wasted full-doc call on Harper FPs `"Inga"`, `"fipple"`) |
| `cheese.txt` | **`opt_b_sent` (Winner)** | **5/42** | n/a | **0** | **7 (7/0/0)** | **0.7 s** | **0** | **0 sent** |
| `spoon.txt` | Pass 1 (guarded) | 10/42 | n/a | 0 | 13 (13/0/0) | — | — | baseline |
| `spoon.txt` | `opt_a` / `opt_b_fast` | 10/42 | n/a | 0 | 14 (13/0/1) | 86.0 s | 1 | 0 sent (wasted full-doc call on Harper mass-noun FPs) |
| `spoon.txt` | **`opt_b_sent` (Winner)** | **10/42** | n/a | **0** | **13 (13/0/0)** | **1.0 s** | **0** | **0 sent** |
| `essay.txt` | Pass 1 (guarded) | 81/172 | 77/115 | 0 | 144 (141/0/3) | — | — | baseline |
| `essay.txt` | `opt_b_fast` (para + raw lint) | 81/172 | 77/115 | 0 | 149 (148/0/1) | 291.6 s | 14 | 6 sent (restored `or invested time`, fixed P23, but 11/14 calls were raw linter FPs; caused collateral reverts in P10 & bogus `"to "` in P24) |
| `essay.txt` | **`opt_b_sent` (Winner)** | **81/172** | **77/115** | **0** | **141 (140/0/1)** | **22.8 s** | **3** | **2 sent (surgical wins only — 0 collateral edits!)** |

### Exact `opt_b_sent` delta on `essay.txt` (4,579 words, 172 sentences)

Only **3 total hunks** changed vs. Pass 1 guarded across the entire 4,579-word essay, taking **22.8 s** total:

1. **Paragraph 11 (`Drops substantive words (“invested”, “time”)`)**:
   - Pass 1: `...be that skill, humour, or an escape—AI lacks all of these things.`
   - Pass 2 (`opt_b_sent`): `...be that skill or invested time, humour, an escape, etc.—AI lacks all of these things.`
   - **Result**: restored the dropped `" or invested time"`, kept `humor → humour`, and touched **0** other sentences in Paragraph 11.
2. **Paragraph 23 (`Introduces a repeated word (“as, as”)`)**:
   - Pass 1 (raw): `...almost solely as, as I said, “Althusser’s wife”—and her murder at his hands tends to be what people focus on most.` (guard-rejected)
   - Pass 2 (`opt_b_sent`): `...almost solely as, simply, like I said, “Althusser’s wife”—and her murder at his hands tends to be what people focus on mostly.`
   - **Result**: eliminated the `"as, as"` duplication cleanly with **0** guard rejections remaining on P23.
3. **All other 170 sentences**: **100% byte-identical** to Pass 1.

---

## Decision for Stage 10 production pipeline

Ship **`opt_b_sent` (High-signal sentence-scoped targeted Pass 2, `reasoning_effort: "none"`, `temperature: 0.0`)** in **Thorough** mode:

- **Fast (default)**: Pass 1 chunked rewrite + Stage 5 deterministic guards (`< 1 ms`). Skips Stage E re-linting, skips `d3:mini` meaning-change/adjudication, skips Pass 2, and leaves Stage D explanations **on-demand** (one-click **Explain** button on cards / summary bar).
- **Thorough**:
  1. **Pass 1** (reusing the in-memory `ChunkCache` so upgrading from Fast to Thorough on unchanged text is instant for Pass 1!).
  2. **Post-Pass-1 verification**: Stage E re-lint (Harper + Vale + LanguageTool if enabled) + Stage 5 guards + `d3:mini` meaning-change check (`noul >= 0.60`).
  3. **Pass 2 (`opt_b_sent`)**: runs only on `SentenceGroup`s flagged by `guard_rejected`, `Drops substantive words`, or `d3:mini` meaning-change `optional` flags — with `<before>` / `<after>` surrounding sentences as read-only context. Pressing **Stop** during Pass 2 retains the completed Pass 1 diff.
  4. **Final Stage E verification** (if Pass 2 changed the draft) + **Stage 8 disagreement adjudication** (`d3:mini` `choice` over Harper/Vale/LanguageTool disagreements) + **automatic Stage D explanations**.
