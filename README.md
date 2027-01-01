# Proofread

<img width="2240" height="1408" alt="image" src="https://github.com/user-attachments/assets/f87e8a9a-11a8-4ebe-a9e7-e6d5044598c1" />  

> Alpha state currently; don't expect a polished product!

This is a local-first, Linux desktop native text proofreader. It does one job: light-touch proofreading of UK English with a local LLM, without changing the author's voice. Proofread uses deterministic linters (Harper & Vale), plus a local OpenAI-compatible LLM for corrections.

## Models Tested 
I use Gemma 4 26b via FastFlowLM, and d3:mini via FastFlowLM—so that's the (only) tested configuration. This will probably maybe work with other models well, but I can only say for certain that it works well with the models I have chosen here.  

## Requirements

To build:

- Rust (with Cargo), Node.js and pnpm
- GTK 3, WebKitGTK 4.1 and librsvg, including development headers
- A C toolchain (`base-devel` on Arch)

Optional at runtime:

- [Vale](https://vale.sh), for the extra style rules. The app runs without it.
- An OpenAI-compatible LLM server with a configured proofreading model.
- A server with a `/v1/systemone` endpoint and a decision model (e.g. `d3:mini`), for the optional meaning-change check and linter disagreement adjudication.
- A **self-hosted local LanguageTool server** (off by default, `http://localhost:8010`, optionally with English n-grams for real-word confusables like `meat`/`meet` and `principle`/`principal`). Public LanguageTool cloud URLs are blocked in code. See [packaging/languagetool/README.md](packaging/languagetool/README.md) for the exact setup, disk footprint (~8.3 GB download / ~14 GB extracted), and removal steps.

## Installation

On Arch Linux, you can simply run `./install.sh` or `paru -S proofread`

For other distros, build the AppImage with:

```fish
pnpm bundle:appimage
```

The AppImage is written to `src-tauri/target/release/bundle/appimage/`.

## Development

Built with Tauri v2, Svelte 5 (TypeScript, SvelteKit), CodeMirror 6 and a Rust backend using system Rust.

```fish
pnpm install
pnpm tauri dev
```

Checks:

```fish
pnpm check
pnpm test:unit
pnpm test:rust
pnpm build
```

Opt-in readability evaluation against the configured model (tuning set and held-out samples are printed separately):

```fish
cargo test --manifest-path src-tauri/Cargo.toml --test readability_samples -- --ignored --nocapture
```

Opt-in proofreading evaluation over `samples/eval/` using the real pipeline, three runs per case:

```fish
cargo test --manifest-path src-tauri/Cargo.toml --test eval_samples -- --ignored --nocapture
```

The runner covers the fixed short cases and every `samples/eval/*.txt` input; a matching `<name>.kagi.txt` is used as a reference, not an answer key. Short cases run with an empty context; set `PROOFREAD_EVAL_SHORT_ONLY=1` to skip the long inputs. Every run's output and `report.md` are written to `samples/eval/out/` (override the directory with `PROOFREAD_EVAL_OUT_DIR`), reporting short-case pass/fail, sentences changed, Kagi overlap, paragraph breaks lost and time. The baseline is recorded in `samples/eval/BASELINE.md`. The optional decision check is not run because it never changes the corrected text.

Stage 3 comparison of seven prompt and output variants runs from `experiments/` without changing the app:

```fish
cargo run --manifest-path experiments/Cargo.toml --release
```

It writes one folder per variant under `experiments/out/` with every run's output, unified diffs against the original for long inputs, and a summary; see `experiments/README.md` and `experiments/REPORT.md`.

`pnpm test:rust` runs the Rust tests and regenerates `src/lib/types.ts` via ts-rs. Do not edit that file by hand.

## Personalising decision checks with voice history

If you use a local `/v1/systemone` decision model (such as `d3:mini`) in **Thorough** mode, Proofread can learn your editing tolerances over time — for instance keeping intentional profanity, rhetorical fragments, contractions, or punctuation rhythm — without fine-tuning or extra models. Everything stays on disk and both toggles start **off by default**.

1. **Enable local feedback logging**: open **Settings (`Ctrl+,`) → Feedback log** and tick **Log accept, reject and undo decisions locally**. Each time you accept or reject a card, Proofread appends that edited sentence pair and metadata to `~/.config/proofread/feedback.jsonl` (never full documents, never sent anywhere, and deletable at any time from Settings).
2. **Enable voice-history personalisation**: open **Settings (`Ctrl+,`) → Decision model**, make sure the decision check is turned on, and tick **Use past feedback to personalise decision checks**. When judging whether an edit changes your meaning or resolving a linter disagreement, Proofread retrieves the most similar past decisions locally and shows them to the decision model as read-only examples.
3. **Optional — test on your own log**: voice history works best once you have logged ~300 accept/reject decisions (Settings displays your current count next to the toggle). You can verify whether it actually improves agreement on your own writing with the chronological 80/20 holdout check:

```fish
cargo test --manifest-path src-tauri/Cargo.toml --test voice_history_eval evaluate_voice_history_on_real_feedback_log -- --ignored --nocapture
```

## Where files live on disk

Proofread keeps all local data in plain, human-editable XDG paths (no cloud sync, no telemetry, no hidden databases):

- `~/.config/proofread/settings.json` — providers, model selection, context, linter toggles, per-category protected-span toggles, and optional feature flags (created with defaults on load; legacy settings/presets migrate once without deleting old preset files).
- `~/.config/proofread/window.json` — remembered window size (clamped to the current monitor on launch; split ratio and analysis panel height/collapse are stored locally in the app).
- `~/.config/proofread/dictionary.txt` — personal dictionary (one word per line; merged live into Harper and filtered from LanguageTool spelling matches).
- `~/.config/proofread/vale/` — shipped UK Vale config (`default-uk.ini`) and `LocalProof` style rules (manageable with **Run vale sync** in Settings).
- `~/.config/proofread/feedback.jsonl` — optional accept/reject decision log (**off by default**; stores edited sentence pairs and metadata only, never raw full documents; deletable from Settings).
- `~/.local/share/languagetool/ngrams/` — optional LanguageTool English n-gram index if you run the self-hosted container in [packaging/languagetool/README.md](packaging/languagetool/README.md).

You can paste text directly, drag and drop a `.txt` or `.md` file onto the input box, or pass a `.txt`/`.md` path on the command line (used by the desktop MIME association). Proofread reads the text as a one-shot paste and never edits files in place.

Test fixtures live in `samples/`.

