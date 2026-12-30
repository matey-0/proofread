# Stage 3 copy-edit experiment

A standalone script that compares seven prompt and output variants over the short regression cases and every long input in `samples/eval/`. It uses the app library for linting, prompt grounding, cleanup, retries, diffing and verification, without changing the app's prompt or pipeline.

## Variants

- (a) `a_current_whole` — the app's current prompt, whole text in one request.
- (b) `b_principles_whole` — the editing principles from `PLAN.md`, whole text in one request.
- (c) `c_principles_chunked` — the principles, ~400 words at a time at paragraph boundaries, with capped neighbouring paragraphs (~120 words / 2–3 sentences) as read-only context.
- (d) `d_principles_chunked_no_hints` — like (c), without linter hints (also evaluates post-edit linter reconciliation: high-confidence Stage A Spelling/Grammar findings that persist after the ungrounded pass).
- (e) `e_principles_chunked_hard_hints` — like (c), plus local hints marking possibly hard sentences (very long, many nominalisations, stacked hedges), described as possibly intentional.
- (f) `f_principles_chunked_error_only` — like (c), with error-only, suggestion-free grounding (only Spelling & Grammar span locations; no replacement arrows and no Style/WeaselWords/FillerPhrases rules).
- (g) `g_principles_chunked_sparse` — like (c), with sentence-indexed sparse JSON edits (`{"edits":[{"id":N,"text":"..."}]}`) returning only changed sentences so untouched sentences and whitespace stay byte-identical.

Short cases run with an empty context; long cases use the configured context (`Use Oxford commas` in the baseline settings), and each case runs three times.

## Run

```fish
cargo run --manifest-path experiments/Cargo.toml --release
```

Optional flags: `--variant a,b,...`, `--case essay,tiths-sentence`, `--kind short|long`, `--temperature 0.0`, `--out DIR`, and `--resume` (skip runs that already have an output text file).

Every run's output is written to `experiments/out/<variant>/<case>.run<N>.txt` (or `.error.txt` on failure), with run metadata (including automated red flags and post-edit reconciliation metrics) in the matching `.json`. Every long-input run also gets a unified diff against the original in `<case>.run<N>.diff`. The generated `experiments/out/summary.md` records short-case pass/fail, long-case metrics, automated red flags and run-to-run instability. Outputs under `experiments/out/` are local and gitignored; findings and the manual review are in `REPORT.md`.
