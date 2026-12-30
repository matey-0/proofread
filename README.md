# Proofread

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
- A server with a `/v1/systemone` endpoint and a decision model, for the optional decision check.

## Installation

On Arch Linux, you can simply run `./install.sh`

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

Config is plain JSON under `~/.config/proofread/` (`settings.json` and `vale/`). Missing files are created with defaults on load; malformed files are reported and left untouched. Legacy settings files and their active preset context/toggles migrate once into `settings.json`; old preset files are left untouched.

Test fixtures live in `samples/`.

