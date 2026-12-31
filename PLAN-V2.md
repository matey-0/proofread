# Proofread: next plan (v2 roadmap)

Stages 1–6 in `PLAN.md` are complete. This file tracks follow-up work for the `gemma4-it:26b-a4b` + `d3:mini` setup: calibration, second-opinion tooling, voice personalisation, speed improvements without losing Gemma's prose quality, and everyday editorial polish.

## Ground rules (unchanged)

- Work one stage at a time; run `cargo test`, `pnpm test:unit`, `pnpm check` and `pnpm build`, commit, report and **stop**.
- Keep one fixed proofreading behaviour (conservative UK English copy-editing). No mode sprawl, presets, formality sliders or tone pickers.
- Never send user text anywhere except user-configured local/LAN endpoints.
- Every optional detector or model check starts **off by default** and stays only if it beats the current baseline on `samples/eval/`.
- Never put sample text into prompts; keep all prompt text in `src-tauri/src/llm/prompts.rs` with snapshot tests.
- Ask before adding dependencies larger than ~5 MB or any runtime network dependency.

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

## Stage 8: Disagreement adjudication (`d3:mini` as tie-breaker)

Optional, off by default; keep only if it improves recall/precision over Stage 7.

- **Trigger**: run only when Harper (or LanguageTool, once added) and Gemma 4 26B disagree on an overlapping span:
  1. Linter flags a substantive spelling/grammar error that Gemma left unchanged (missed typo/real-word error), or
  2. Linter and Gemma propose different replacements for the same span.
- **Adjudication**: ask `d3:mini` (via `/v1/systemone`) to choose among:
  - Keep the author's original
  - Use Gemma's edit
  - Use the linter's suggestion (skipping any word in `~/.config/proofread/dictionary.txt`)
- **UI**: when `d3:mini` prefers the linter's fix (or disagrees with Gemma), surface the alternative as a one-click option on the card rather than silently overwriting Gemma's choice.

---

## Stage 9: Self-hosted LanguageTool & standalone GECToR trial

Both stay strictly local/offline and opt-in; benchmark each on `samples/eval/` before shipping in the app.

### Track A — Self-hosted LanguageTool
- Connect to a user-configured local LanguageTool server (default `http://localhost:8010/v2/check`, `language=en-GB`, never the public cloud API), off by default in Settings with a Test button.
- Focus on **real-word confusables and grammar gaps** that Harper misses (`meat`/`meet`, `principle`/`principal`, `complement`/`compliment`, `it’ve`, awkward missing words).
- **Hard lesson from Stage 2/3**: use LanguageTool for UI underlines, Stage E substantive verification, and Stage 8 disagreement adjudication — **do not** inject its style/picky rules into Gemma's rewrite prompt.

### Track B — GECToR standalone trial (outside `src-tauri/` first)
- Build a small standalone evaluation harness in `experiments/` against a local GECToR model (e.g. ONNX/Python server) on `samples/eval/`.
- Test two concrete roles:
  1. **Fast high-recall pre-scanner / sentence router**: if GECToR runs in < 500 ms over a 4,500-word essay and accurately flags which sentences need attention, test whether routing only flagged sentences (plus context) to Gemma cuts runtime by 2× without hurting Gemma's copy-edit quality.
  2. **Second-opinion verifier**: measure whether GECToR catches genuine errors Gemma missed without introducing false positives.
- Integrate into the app only if the standalone trial clearly beats the Stage 7 baseline (and check dependency size before adding any runtime crate).

---

## Stage 10: Voice history (feedback-driven personalisation)

Unlocked once `~/.config/proofread/feedback.jsonl` holds ~300 real accept/reject decisions.

- **Local retrieval (pure Rust, zero extra models)**: retrieve the top 3–5 most similar past accept/reject decisions from `feedback.jsonl` using lightweight lexical/n-gram + category/guard similarity.
- **Prompting `d3:mini`**: include those retrieved past choices as read-only examples in `d3:mini`'s System One state when judging meaning changes or disagreements, so the checker learns your tolerances (e.g. profanity, rhetorical fragments, punctuation rhythm, register).
- **Evaluation gate**: hold back the most recent 20% of logged decisions chronologically and test whether retrieved history improves `d3:mini`'s agreement with your actual choices over zero-shot `d3:mini`. Keep only if it wins.

---

## Stage 11: Speed without giving up Gemma 4 26B quality

Targeted speedups that preserve full-chunk prose quality:

- **Prompt-only sparse JSON test (`experiments/`)**: re-run `dg` *without* `response_format: json_schema` (plain prompt-instructed JSON only) to check whether constrained grammar decoding caused the 2 short-case regressions and the `essay.txt` slowdown. Only revisit sparse mode if it achieves full quality parity with `app`.
- **Leaner neighbour context (`<before>`/`<after>`)**: benchmark trimming neighbour context from ~120 words / 3 sentences down to ~60–80 words / 2 sentences — cuts prompt prefill tokens on every chunk and increases per-chunk cache hit rates when editing near paragraph boundaries.
- **On-demand Stage D explanations**: right now Stage D asks Gemma to explain *every* correction automatically right after a proofread finishes (extra model call right when you want to start reviewing). Switch to generating the one-sentence summary + reasons for flagged/substantive cards only, with a one-click **Explain** button on any card (or make auto-explain a lightweight toggle).
- **Optional chunk concurrency**: default `1` (best for single-slot NPU servers like FastFlowLM), configurable `1–4` for multi-slot llama.cpp / vLLM servers.

---

## Stage 12: Editorial UX & polish nice-to-haves

Quality-of-life improvements for daily writing sessions, keeping the flat "Editor's Desk" design (`DESIGN.md`):

- **Flagged-only quick triage filter**: add a `Flagged` filter option in the Corrections tab (`Protected`, `Guard`, `Optional`) so on a 140-edit essay you can review the 4–8 risky edits first in seconds, then skim the rest.
- **Editable suggestion on a card**: let you tweak a card's replacement inline (e.g. fix `later with` → `later into`) before accepting, rather than rejecting and re-editing in the left pane.
- **Apply reviewed output to input**: extend the selection-mode "Apply to input" button to whole-document runs (pushing the accepted/rejected right pane back into CodeMirror as a single undoable transaction for second-pass editing).
- **Step through highlights (`Prev / Next`)**: when clicking a Consistency or Repetition note, scroll the output pane to the first match and show a compact `1 / N` Prev/Next stepper.
- **Per-category protected-span toggles**: keep all protected-span guards on by default, with quiet toggles in Options/Settings if you're editing fiction and want dialogue copy-edited while still protecting numbers, URLs, code and proper nouns.
- **File open, save & drag-and-drop**: open `.txt` / `.md` files directly (or drag onto the input pane) and save back in place alongside Copy and Export.
- **Vale sync button in Settings** (`SPEC.md` §12): a "Run `vale sync`" button that streams sync output and lists active styles from `~/.config/proofread/vale/`.
- **Remember desk layout**: persist window size, split divider ratio, and analysis panel height/collapsed state across restarts.
- **Packaging polish**: verify `./install.sh`, Arch `PKGBUILD`, `.desktop` MIME associations (`text/plain`, `text/markdown`), and `pnpm bundle:appimage` on Wayland and X11.
