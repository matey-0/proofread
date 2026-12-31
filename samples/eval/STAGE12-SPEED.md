# Stage 12: Speed without giving up Gemma 4 26B quality

Recorded 2026-12-31 using `experiments/src/stage12_speed.rs` against live `gemma4-it:26b-a4b` on FastFlowLM (`http://localhost:52626`, temperature `0.0`).

---

## Experiment 1: Prompt-only sparse JSON (`dg` without `response_format: json_schema`)

Tested whether removing `response_format: json_schema` (using plain prompt-instructed JSON `{"edits":[{"id":1,"text":"..."}]}` parsed defensively with `sparse::parse_sparse_edits`) resolves the Stage 3/5 sparse-mode quality regressions and recovers speed.

Command:
```fish
cargo run --manifest-path experiments/Cargo.toml --release --bin stage12_speed -- --sparse
```

### Short cases (13 Stage 7 cases, empty context)

| Metric | Full-chunk `app` (Stage 7 baseline) | Prompt-only sparse JSON (NO `json_schema`) |
| --- | --- | --- |
| Raw pass | **12/13** | 10/13 |
| Post-Stage-5-guard pass | **13/13** | **11/13 (FAIL)** |
| Retries | 0 | 0 |
| Regressions | none | `tiths-sentince` → `"Tiths is a sentence."`; `apples-pears-plums` → `"We bought apples, pears and plums."` (broke asyndetic list) |

### Long samples (context `Use Oxford commas`)

| Sample | Full-chunk Stage 7 time | Prompt-only sparse time | Full-chunk sent. changed | Sparse sent. changed | Delta vs. Stage 7 |
| --- | --- | --- | --- | --- | --- |
| `aif.txt` | 20.0 s | 6.9 s (`2.9×`) | 1/8 | 1/8 | 0 sent |
| `gadfly.txt` | 14.4 s | 13.0 s (`1.1×`) | 0/1 | 0/1 | 0 sent |
| `cheese.txt` | 55.7 s | 25.1 s (`2.2×`) | 5/42 (8 corr) | 6/42 (8 corr) | 5 sent |
| `spoon.txt` | 83.8 s | 47.7 s (`1.8×`) | 10/42 (13 corr) | **13/42 (17 corr)** | **12 sent (over-editing)** |

**Verdict:** **Rejected.** Even without `response_format: json_schema`, sentence-indexed sparse JSON fails quality parity (`11/13` short cases, breaking an asyndetic list and missing a double-typo recovery, and over-editing `spoon.txt` `13/42` vs `10/42`). Full-chunk prose rewriting remains the production format.

---

## Experiment 2: Leaner `<before>`/`<after>` neighbour context

Compared `120 words / 3 sentences` (current) against `80 words / 2 sentences` and `60 words / 2 sentences` on multi-chunk long samples using full-chunk prose rewriting.

Command:
```fish
cargo run --manifest-path experiments/Cargo.toml --release --bin stage12_speed -- --context
```

| Sample | Cap (`words / sentences`) | Total neighbour context words | Wall time | Sent. changed | Corrections | Delta vs. Stage 7 (`120w/3s`) |
| --- | --- | --- | --- | --- | --- | --- |
| `cheese.txt` | `120w / 3s` | 71 | 55.7 s | 5/42 | 8 | 0 sent |
| `cheese.txt` | **`80w / 2s`** | **54 (`-24%`)** | **55.5 s** | **5/42** | **8** | **0 sent** |
| `cheese.txt` | `60w / 2s` | 54 (`-24%`) | 55.3 s | 5/42 | 8 | 0 sent |
| `spoon.txt` | `120w / 3s` | 257 | 83.8 s | 10/42 | 13 | 0 sent |
| `spoon.txt` | **`80w / 2s`** | **126 (`-51%`)** | 84.2 s | **10/42** | 14 | 1 sent |
| `spoon.txt` | `60w / 2s` | 126 (`-51%`) | 81.5 s | 10/42 | 14 | 1 sent |

**Verdict:** **Adopt `80 words / 2 sentences`** (`DEFAULT_CONTEXT_WORDS = 80`, `DEFAULT_CONTEXT_SENTENCES = 2` in `src-tauri/src/llm/chunk.rs`). Cuts neighbour prompt prefill words by 24–51% on multi-chunk documents and reduces boundary `ChunkCacheKey` invalidations when editing near paragraph boundaries, while maintaining full-chunk quality.

---

## Shipped in Stage 12

1. **Leaner neighbour context:** trimmed `DEFAULT_CONTEXT_WORDS` (`120` → `80`) and `DEFAULT_CONTEXT_SENTENCES` (`3` → `2`).
2. **Optional chunk concurrency (`chunkConcurrency`: `1–4`, default `1`):** keeps `1` (sequential live streaming) as default for single-slot NPU servers such as FastFlowLM, and executes up to `2–4` chunks in parallel via a bounded Tokio `Semaphore` + `JoinSet` for multi-slot `llama.cpp` / `vLLM` servers while preserving exact chunk order, whitespace, `ChunkCache` reuse, and partial-cancel retention.
