# Proofread: next plan (v2 roadmap)

Stages 1–6 in `PLAN.md` are complete. This file tracks follow-up work for the `gemma4-it:26b-a4b` + `d3:mini` setup: calibration, second-opinion tooling, voice personalisation, speed improvements without losing Gemma's prose quality, and everyday editorial polish.

## Ground rules (unchanged)

- Work one stage at a time; run `cargo test`, `pnpm test:unit`, `pnpm check` and `pnpm build`, commit, report and **stop**.
- Keep one fixed proofreading behaviour (conservative UK English copy-editing). No mode sprawl, presets, formality sliders or tone pickers.
- Never send user text anywhere except user-configured local/LAN endpoints.
- Every optional detector or model check starts **off by default** and stays only if it beats the current baseline on `samples/eval/`.
- Never put sample text into prompts; keep all prompt text in `src-tauri/src/llm/prompts.rs` with snapshot tests.
- Ask before adding dependencies larger than ~5 MB or any runtime network dependency.
- **Primary workflow is paste → proofread → review → copy/export**: treat the left pane as a clean input box rather than investing in full text-editor features.

---

## Stage 7: Live calibration & baseline refresh (`gemma4 26b` + `d3:mini`) (complete)

Measure the full Stage 6 app as shipped before adding new moving parts.

- **Full post-guard baseline**: run `eval_samples` (extended to log both raw output and post-Stage-5-guard output) across all 13 short cases and all 5 long samples (`aif.txt`, `gadfly.txt`, `cheese.txt`, `spoon.txt`, `essay.txt` with `essay.kagi2.txt` as reference). Record in `samples/eval/BASELINE-V2.md`.
- **Calibrate `d3:mini` on meaning-change checks**:
  - Test `d3:mini` live against FastFlowLM `/v1/systemone` to confirm whether 6-sentence batches work directly or hit the single-item fallback, and tune `DECISION_BATCH_SIZE` accordingly.
  - Plot `d3:mini`'s `noul` scores on known meaning-changing edits (litotes flips, dropped phrases like `or invested time`, altered allusions like `consider a lobster`) vs. sound copy edits (`a more` → `a little more`, `double-worse` → `doubly worse`, `self-aggrandizing` → `self-aggrandising`). Adjust `MEANING_CHANGE_THRESHOLD` (currently `0.70`) from real data rather than guesswork.
- **Close remaining micro-gaps**:
  - Check whether a crisp missing-terminal-punctuation note in Principle 1 recovers `We will meat at noon tomorrow` → `We will meet at noon tomorrow.` without breaking intentional fragments (`No fuss. No drama. Just the work.`).
  - Check whether substantive multi-word deletions (e.g. dropping `or invested time` from a list) should trigger a lightweight deterministic warning chip or priority check.

---

## Stage 8: Disagreement adjudication (`d3:mini` as tie-breaker) (complete)

Optional, off by default (`decisionModel.adjudicateDisagreements: false`); verified live against `d3:mini` `/v1/systemone` (`"type": "choice"`) on 10 controlled cases (5/5 Trigger 1 separation, `p >= 0.94` vs `p <= 0.15`; 2/2 competing linter wins `p >= 0.77`) and all 26 real Harper disagreements across the 5 Stage 7 long samples (`0/26` false positives).

- **Trigger**: run only when Harper (or LanguageTool, once added) and Gemma 4 26B disagree on an overlapping span:
  1. Linter flags a substantive spelling/grammar error that Gemma left unchanged (missed typo/real-word error), or
  2. Linter and Gemma propose different replacements for the same span.
- **Adjudication**: ask `d3:mini` (via `/v1/systemone` `"type": "choice"`) to choose among:
  - Keep the author's original
  - Use Gemma's edit
  - Use the linter's suggestion (skipping any word in `~/.config/proofread/dictionary.txt` and protected spans)
- **UI**: when `d3:mini` prefers the linter's fix (or disagrees with Gemma), surface the alternative as a one-click option on the card (`Use Harper: “…”` / reversible `Use Model: “…”`) rather than silently overwriting Gemma's choice.

---

## Stage 9: Self-hosted LanguageTool & standalone GECToR trial (complete)

Both stay strictly local/offline and opt-in; benchmark each on `samples/eval/` before enabling by default or shipping GECToR inside `src-tauri/`.

### Track A — Self-hosted LanguageTool (implemented, off by default)
- Added `settings.languagetool` (`enabled: false`, default `http://localhost:8010`, `language=en-GB`, `level=default`) with hard public-cloud URL blocking (`languagetool.org` / `languagetoolplus.com`), a **Test** button in Settings, personal-dictionary filtering, and an opt-in live benchmark (`src-tauri/tests/languagetool_eval.rs`).
- Focuses on **real-word confusables and grammar gaps** that Harper misses (`meat`/`meet`, `principle`/`principal`, `complement`/`compliment`, `it’ve`, awkward missing words).
- **Hard lesson from Stage 2/3 enforced in code**: LanguageTool runs for UI underlines, Stage E substantive verification, and Stage 8 disagreement adjudication (outranking Harper on `Grammar` confusables) — `prompts::grounding_diagnostics` explicitly excludes `DiagnosticSource::LanguageTool` so it is never injected into Gemma's rewrite prompt.

### Track B — GECToR standalone trial (complete — rejected for app integration)
- Built the standalone zero-dependency evaluation harness in `experiments/gector/` (`eval_gector.py`, `test_eval_gector.py`, `README.md`) and benchmarked `gotutiyan/gector-roberta-base-5k` live on ROCm GPU against `samples/eval/` (alone, combined with LanguageTool 6.8, and adjudicated by `d3:mini`). Full numbers recorded in `samples/eval/STAGE9-TRIAL.md`.
- **Outcome**: Do **not** integrate GECToR into `src-tauri/`.
  1. **Role 1 (Pre-scanner / router) failed**: ~25 s on `essay.txt` (vs. `< 500 ms` target) and only **40.7%** recall of Stage 7 Gemma edits (`65.4%` even combined with LanguageTool; `10.0%` on `spoon.txt`).
  2. **Role 2 (Second-opinion verifier) failed**: weaker edits than Gemma 4 26B and surfaced title/voice regressions (`Today is a Last Day on Earth` → `Today is the Last Day on Earth`) even after `d3:mini` adjudication.

### Track C — Self-hosted LanguageTool + English n-grams integration & GitHub docs (complete)
- **Classification & timeouts**:
  - Prioritise `CONFUSED_WORDS` / `CONFUSION` rules *before* `misspelling` in `src-tauri/src/lint/languagetool.rs` so n-gram real-word confusables (`meat`/`meet`, `principle`/`principal`, `complement`/`compliment`, `brakes`/`breaks`) are always `Category::Grammar` (outranking Harper in Stage 8 adjudication and never hidden by personal-dictionary spelling filters).
  - Use realistic timeouts for paste + proofread (`10 s` for input-box lint, `20 s` for Stage A / Stage E proofread checks) so cold JVM startup and 4,500-word n-gram checks never spuriously time out.
  - Detect active n-gram support in the Settings **Test** button (`probe_endpoint` runs a tiny n-gram confusable probe alongside the spelling check and reports e.g. `LanguageTool 6.8 (n-grams active) answered in 42 ms.`).
- **Clean GitHub-ready packaging & documentation**:
  - Add `packaging/languagetool/` with a portable Podman Quadlet (`languagetool.container`), a `compose.yaml` (Docker/Podman Compose), a transparent setup script (`setup-ngrams.fish`) using XDG paths (`$XDG_DATA_HOME/languagetool/ngrams`, default `~/.local/share/languagetool/ngrams` — zero hardcoded user paths), and a clear `packaging/languagetool/README.md` documenting exact download URL, disk size (~8.3 GB zip / ~14 GB extracted), RAM usage (`Java_Xmx=2g`), `127.0.0.1:8010` localhost-only binding, and removal steps.
  - Document the optional local LanguageTool + n-grams setup clearly in the top-level `README.md` (alongside where config, dictionary, Vale styles, and optional feedback logs live on disk).
- **Live verification**: download `ngrams-en-20150817.zip` locally, run `erikvl87/languagetool` with `/ngrams:ro`, re-run `languagetool_eval` + Stage 8 `d3:mini` adjudication across confusables and all 5 long samples, and record before/after results in `samples/eval/STAGE9-TRIAL.md`.

---

## Stage 10: `Fast | Thorough` depth toggle & Pass 2 verification (complete)

Same fixed UK English light-touch copy-editing behaviour and same configured model — no Basic/Standard/Best modes, presets, or aggressiveness sliders. The toggle only controls **pipeline depth**: how many verification and second-look passes run.

- **UI & defaults**:
  - Compact 2-state segmented control (`Fast | Thorough`, matching `Diff | Clean` in `RightHeader`) placed in the top-left header (`LeftHeader`) next to **Proofread**.
  - Persisted `depth: "fast" | "thorough"` setting in `settings.json`, defaulting to **`fast`**.
  - Update `AGENTS.md` and `SPEC.md` to distinguish this two-state pipeline depth toggle from the removed editorial modes/presets.
- **What each depth runs**:
  - **Fast (default)**: Pass 1 chunked rewrite + Stage 5 deterministic guards (< 1 ms: protected spans, repeated-word / paragraph-break guards). Skips Pass 2, skips `d3:mini` decision/disagreement checks, skips post-pass linter re-verification, and switches Stage D hunk explanations to **on-demand** (one-click **Explain** button on a card) so review starts immediately.
  - **Thorough**: Pass 1 → post-Pass-1 verification (Harper + Vale / LanguageTool if enabled + Stage 5 guards) → `d3:mini` checks (meaning-change + Stage 8 linter disagreement adjudication) → **Pass 2 second-look repair** → final Stage E verification → automatic Stage D explanations.
  - **Free Fast → Thorough upgrade**: reuse the in-memory Pass 1 chunk cache when switching from `Fast` to `Thorough` on unchanged text so Pass 1 isn't re-run from scratch.
  - **Progress & partial cancel**: show clear phase progress (`Pass 1 of 2` → `Checking draft` → `Pass 2 of 2` → `Checking meaning`), and pressing **Stop** during Pass 2 retains the completed Pass 1 diff instead of discarding it.
- **Benchmark Pass 2 in `experiments/` before shipping** (must beat Pass 1 on `samples/eval/` without increasing over-editing or voice drift):
  - **Option A — Full auditor pass**: pass both `<original>` and `<draft>` (plus post-Pass-1 linter findings) with a strict auditor prompt (fix missed clear errors; revert Pass 1 edits that distorted meaning or voice; do not polish sound prose).
  - **Option B — Targeted thinking pass (`think: true`)**: send only flagged/suspicious sentences (residual linter errors, `d3:mini` flags, Stage 5 guards, heavy multi-word edits) with their full surrounding paragraph (both before and after) to Gemma 4 26B with `think: true` — avoiding over-editing untouched prose and addressing lookahead (`context-after`) errors.
  - **Option C — Hybrid**: full auditor / brief thinking pass on short drafts (≤ 1 chunk), targeted pass on multi-chunk documents.
  - Include new `context-before` and `context-after` regression cases in `samples/eval/` alongside the existing 13 short cases and 5 long samples.

---

## Stage 11: Voice history (feedback-driven personalisation) (complete)

Unlocked once `~/.config/proofread/feedback.jsonl` holds ~300 real accept/reject decisions.

- **Local retrieval (pure Rust, zero extra models)**: retrieve the top 3–5 most similar past accept/reject decisions from `feedback.jsonl` using lightweight lexical/n-gram + category/guard similarity.
- **Prompting `d3:mini`**: include those retrieved past choices as read-only examples in `d3:mini`'s System One state when judging meaning changes or disagreements, so the checker learns your tolerances (e.g. profanity, rhetorical fragments, punctuation rhythm, register).
- **Evaluation gate**: hold back the most recent 20% of logged decisions chronologically and test whether retrieved history improves `d3:mini`'s agreement with your actual choices over zero-shot `d3:mini`. Keep only if it wins.

---

## Stage 12: Speed without giving up Gemma 4 26B quality (complete)

Targeted speedups that preserve full-chunk prose quality:

- **Prompt-only sparse JSON test (`experiments/`)**: re-run `dg` *without* `response_format: json_schema` (plain prompt-instructed JSON only) to check whether constrained grammar decoding caused the 2 short-case regressions and the `essay.txt` slowdown. Only revisit sparse mode if it achieves full quality parity with `app`.
- **Leaner neighbour context (`<before>`/`<after>`)**: benchmark trimming neighbour context from ~120 words / 3 sentences down to ~60–80 words / 2 sentences — cuts prompt prefill tokens on every chunk and increases per-chunk cache hit rates when editing near paragraph boundaries.
- **Optional chunk concurrency**: default `1` (best for single-slot NPU servers like FastFlowLM), configurable `1–4` for multi-slot llama.cpp / vLLM servers.

---

## Stage 13: Review & workflow polish nice-to-haves (complete)

Quality-of-life improvements focused on the primary **paste → proofread → review → copy/export** workflow (keeping the left pane as a simple input box rather than a full text editor, and preserving the flat "Editor's Desk" design in `DESIGN.md`):

- **Flagged-only quick triage filter**: add a `Flagged` filter option in the Corrections tab (`Protected`, `Guard`, `Optional`, `Alternative`) so on a 140-edit essay you can review the 4–8 risky edits first in seconds, then skim the rest.
- **Editable suggestion on a card**: let you tweak a card's replacement inline (e.g. fix `later with` → `later into`) before accepting, rather than rejecting and re-editing in the left pane.
- **Apply reviewed output back to input**: extend the selection-mode "Apply to input" button to whole-document runs (pushing the accepted/rejected right pane back into the input box as a single undoable transaction for second-pass proofreading).
- **Step through highlights (`Prev / Next`)**: when clicking a Consistency or Repetition note, scroll the output pane to the first match and show a compact `1 / N` Prev/Next stepper.
- **Per-category protected-span toggles**: keep all protected-span guards on by default, with quiet toggles in Options/Settings if you're proofreading fiction and want dialogue copy-edited while still protecting numbers, URLs, code and proper nouns.
- **Drag-and-drop file paste**: allow dropping a `.txt` / `.md` file onto the input box to load its text quickly (without turning the app into an in-place file editor).
- **Vale sync button in Settings** (`SPEC.md` §12): a "Run `vale sync`" button that streams sync output and lists active styles from `~/.config/proofread/vale/`.
- **Remember desk layout**: persist window size, split divider ratio, and analysis panel height/collapsed state across restarts.
- **Packaging polish**: verify `./install.sh`, Arch `PKGBUILD`, `.desktop` MIME associations (`text/plain`, `text/markdown`), and `pnpm bundle:appimage` on Wayland and X11.
