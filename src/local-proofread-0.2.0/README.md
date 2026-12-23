# Local Proofread

A local-first Linux desktop proofreader: deterministic linters (Harper, Vale), a local OpenAI-compatible LLM, and pure-code analytics in one native window. `SPEC.md` is the design source of truth.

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

Config is plain JSON under `~/.config/local-proofread/` (`settings.json`, `presets/<slug>.json`). Missing files are created with defaults on load; malformed files are reported and left untouched.

Test fixtures live in `samples/`.

## Shortcuts

- Ctrl+Enter — proofread
- Ctrl+Shift+V — paste from clipboard and proofread
- Ctrl+Shift+C — copy the clean corrected text
- Alt+1 / Alt+2 / Alt+3 — Basic / Standard / Best mode
- Ctrl+, — settings
- Esc — close an open popover or dialog

## Packaging

Build the AppImage with:

```fish
pnpm bundle:appimage
```

The AppImage is written to `src-tauri/target/release/bundle/appimage/`.

For Arch Linux, place a release source tarball next to `PKGBUILD` (the archive command is at the top of the file) and run `makepkg`. The package installs the binary, `packaging/local-proofread.desktop` and the app icons.

## Dependencies

The app uses the official Tauri clipboard manager and dialog plugins for clipboard access and the export save dialog.
