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

`pnpm test:rust` runs the Rust tests and regenerates `src/lib/types.ts` via ts-rs. Do not edit that file by hand.

Config is plain JSON under `~/.config/local-proofread/` (`settings.json`, `presets/<slug>.json`). Missing files are created with defaults on load; malformed files are reported and left untouched.

Test fixtures live in `samples/`.
