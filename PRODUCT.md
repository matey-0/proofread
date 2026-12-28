# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

<!-- Tauri v2 desktop shell (web-wrapped native). Per impeccable platform rules, web-wrapped native shells remain `web`. -->

## Users

Primary (inferred from repo evidence, not user-confirmed — the init interview could not reach the user): the developer/owner as a single-user desktop writer, and privacy-conscious writers who want local LLM proofreading without sending text to a cloud service. They write and proofread on a Linux desktop and want light-touch UK English corrections reviewed one by one, not a silent rewrite.

Secondary: none confirmed.

## Product Purpose

Local Proofread is a local-first, native Linux desktop proofreader (SPEC.md). It does one job: light-touch proofreading of UK English with a local LLM, without changing the author's voice. It combines deterministic linters (Harper, Vale), a user-configured local OpenAI-compatible LLM (ollama, flm, llama.cpp), and pure-code analytics to deliver the paste → proofread → review-diff workflow: paste text, get a corrected version plus an itemized list of corrections, each individually acceptable or rejectable. Success means: fully offline operation, fast deterministic feedback, and one fixed proofreading behaviour (UK English, Light rules) with one configured provider/model, free-text context and linter/grounding toggles.

## Positioning

A neighboring product cannot truthfully copy: focused light-touch UK English proofreading where the text never leaves the machine except calls to a user-configured localhost/LAN LLM endpoint — no accounts, no cloud, no telemetry — combined with a per-correction diff-review UI. (Inferred from SPEC.md §1 and AGENTS.md; the local-only guarantee is confirmed by repo policy: "Never send user text anywhere except the configured LLM endpoint.")

## Operating Context

- Arch Linux (CachyOS repos), Wayland first, X11 must work; fish shell for dev commands.
- Tauri v2 + Svelte 5 (TypeScript, SvelteKit) + CodeMirror 6 UI; Rust backend; Harper runs in-process (`harper-core`); Vale is an external binary, optional at runtime.
- Target machines run local LLM servers (ollama, flm, llama.cpp) exposing `/v1/chat/completions`; the app queries `GET {base}/v1/models` on first run rather than hardcoding models.
- Config is plain JSON in `$XDG_CONFIG_HOME/proofread/` (default `~/.config/proofread/`): `settings.json` and `vale/`; hand-editable, created with defaults on load. Legacy `presets/<slug>.json` files are left untouched and their active context/toggles migrate into settings once.
- Keyboard-driven: in-app shortcuts for proofread, paste+proofread, copy, settings and closing popovers (SPEC.md §9).
- Focused single-purpose UI: two-pane split with diff review, options popover for context and linter toggles, dark theme by default following system, and native decorations disabled with a custom title-bar drag region.

## Capabilities and Constraints

Confirmed (SPEC.md, README.md, AGENTS.md):

- Goals: paste → corrected text + itemized corrections with per-correction accept/reject; fully offline except the configured LLM endpoint; linter results < 200 ms while typing; one fixed light-touch UK English behaviour with one configured provider/model; small, hackable codebase; plain-file config.
- Non-goals (v1): TTS, dictation, on-screen keyboard; cloud providers, accounts, sync, telemetry; modes, presets, language/formality/reading-level/writing-style/correction-level controls.
- Pipeline: Stage A deterministic lint (Harper + Vale, always runs) → Stage B LLM rewrite → Stage C word-level diff into corrections → Stage D optional explanation pass → Stage E linter verification. Analysis tabs: repetition, statistics, readability, voice — local/pure Rust, LLM only for readability/tone/style/repetition review on demand.
- Constraints: UTF-16 code-unit offsets across the Rust/JS boundary; SPEC.md is the single source of truth (MUST/SHOULD language is binding); prompt text lives in one file with snapshot tests; prefer small pure functions in `diff.rs` and `analysis/*`; Markdown/exception: ask before adding dependencies > ~5 MB or any needing network at runtime; no hardcoded model names or ports outside first-run defaults.
- Acceptance fixtures and grading corpus live in `samples/` (sample1–3 with expected outputs; readability corpus with `kagi.csv`).
- Packaging targets: AppImage and Arch PKGBUILD.

Undecided / open (not confirmed):

- Whether to ever ship beyond the owner's own machine (distribution scope).
- Whether Vale rule packages beyond the shipped `LocalProof` style will be bundled or user-synced.

## Brand Commitments

- Name: "Proofread" — SPEC.md titles the project "Local Proofread"; the shipped binary, package (`proofread`), AppImage and desktop entry are `proofread`; bundle identifier `dev.localproofread.app`. There is no separate "Local Proofread" brand asset; treat "Proofread" as the product name.
- SPEC.md is the binding reference for behavior and layout; where SPEC says MUST, it is binding.
- SPEC.md is the binding reference for the focused layout (two-pane diff review, options popover, correction cards); follow it rather than adding controls from older builds.
- Dark theme by default, follows system theme; native window decorations disabled.
- No brand assets beyond `static/favicon.png`; no logo/wordmark commitments confirmed.

## Evidence on Hand

- `SPEC.md` — design source of truth (architecture, pipeline, UI spec, acceptance criteria).
- `README.md` — dev commands, packaging, shortcuts.
- `samples/sample1..3.txt` + `.out.txt` — proofread fixtures; `samples/readability/` — readability/grading corpus with `kagi.csv`.
- `AGENTS.md` — working agreements (local-only text, no hardcoded models, prompt-file rule, dependency rule, fish).
- `packaging/`, `PKGBUILD`, `.desktop` file — Linux packaging.
- Absences (do not fabricate): no DESIGN.md; no user research, testimonials, benchmarks or deployment claims; no marketing site; no confirmed second user.

## Product Principles

1. Local-first, always: user text goes nowhere except the user-configured LLM endpoint; offline is a feature, not a fallback.
2. One job: light-touch UK English proofreading that respects the author's voice, with no mode or preset sprawl.
3. Deterministic first: linters and pure-code analysis carry the baseline; the LLM adds rewrite, not truth.
4. Small and hackable: plain-file config, readable code, minimal dependencies.
5. Fast feedback: deterministic results in under 200 ms; the LLM streams; nothing blocks what doesn't need it.

## Accessibility & Inclusion

- Committed: full keyboard operation with documented shortcuts (Ctrl+Enter, Ctrl+Shift+V/C, Ctrl+,, Esc); light/dark via system theme (SPEC.md §9).
- Not established: a formal accessibility standard (WCAG target), screen-reader support, or contrast audit. Treat as open; flag before claiming compliance.
