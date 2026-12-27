# Proofread

<img width="2400" height="1674" alt="image" src="https://github.com/user-attachments/assets/4931c396-abe8-4ee6-afe9-def8f7df92a7" />  

This is a local-first, Linux desktop native, text proofreader. Designed to essentially be a clone of Kagi Proofread (via Kagi Translate), because I ran out of fair-use AI tokens. Proofread uses deterministic linters (Harper & Vale), plus local OpenAI-compatible LLMs for more complex changes. LLMs are completely optional, but "Standard" and "Best" proofreading modes will not work without them. 

## Models Tested 
I mainly use the 'light' correction mode in 'best' editing mode. I use Gemma 4 26b via FastFlowLM, and d3:mini via FastFlowLM—so that's the (only) tested configuration. This will probably maybe work with other models well, but I can only say for certain that it works well with the models I have chosen here.  

## Requirements

To build:

- Rust (with Cargo), Node.js and pnpm
- GTK 3, WebKitGTK 4.1 and librsvg, including development headers
- A C toolchain (`base-devel` on Arch)

Optional at runtime:

- [Vale](https://vale.sh), for the extra style rules. The app runs without it.
- An OpenAI-compatible LLM server, needed for Standard and Best modes.
- A server with a `/v1/systemone` endpoint and a decision model, for the optional decision check in Best mode.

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
pnpm test:rust
pnpm build
```

Opt-in readability evaluation against the configured model (tuning set and held-out samples are printed separately):

```fish
cargo test --manifest-path src-tauri/Cargo.toml --test readability_samples -- --ignored --nocapture
```

`pnpm test:rust` runs the Rust tests and regenerates `src/lib/types.ts` via ts-rs. Do not edit that file by hand.

Config is plain JSON under `~/.config/proofread/` (`settings.json`, `presets/<slug>.json`). Missing files are created with defaults on load; malformed files are reported and left untouched.

Test fixtures live in `samples/`.

