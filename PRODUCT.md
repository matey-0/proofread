# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

<!-- Tauri v2 desktop shell (web-wrapped native). Per impeccable platform rules, web-wrapped native shells remain `web`. -->

## Users

Primary (inferred from repo evidence, not user-confirmed — the init interview could not reach the user): the developer/owner as a single-user desktop writer, and privacy-conscious writers who want Kagi Proofread's workflow without sending text to a cloud service. They write and proofread on a Linux desktop and want corrections reviewed one by one, not a silent rewrite.

Secondary: none confirmed.

## Product Purpose

Local Proofread is a local-first, native Linux desktop clone of Kagi Proofread (SPEC.md). It combines deterministic linters (Harper, Vale), a user-configured local OpenAI-compatible LLM (ollama, flm, llama.cpp), and pure-code analytics to reproduce the paste → proofread → review-diff workflow: paste text, get a corrected version plus an itemized list of corrections, each individually acceptable or rejectable. Success means: fully offline operation, fast deterministic feedback, and Kagi-parity controls (language, formality, correction level, context, Basic/Standard/Best modes), with reading level fixed at C2 (Mastery) and writing style at General.

## Positioning

A neighboring product cannot truthfully copy: proofreading where the text never leaves the machine except calls to a user-configured localhost/LAN LLM endpoint — no accounts, no cloud, no telemetry — while reproducing Kagi Proofread's workflow, controls and diff-review UI. (Inferred from SPEC.md §1 and AGENTS.md; the local-only guarantee is confirmed by repo policy: "Never send user text anywhere except the configured LLM endpoint.")

## Operating Context

- Arch Linux (CachyOS repos), Wayland first, X11 must work; fish shell for dev commands.
- Tauri v2 + Svelte 5 (TypeScript, SvelteKit) + CodeMirror 6 UI; Rust backend; Harper runs in-process (`harper-core`); Vale is an external binary, optional at runtime.
- Target machines run local LLM servers (ollama, flm, llama.cpp) exposing `/v1/chat/completions`; the app queries `GET {base}/v1/models` on first run rather than hardcoding models.
- Config is plain JSON in `$XDG_CONFIG_HOME/proofread/` (default `~/.config/proofread/`): `settings.json`, `presets/<slug>.json`, `vale/`; hand-editable, created with defaults on load.
- Keyboard-driven: in-app shortcuts for proofread, paste+proofread, copy, mode switching, settings, popovers (SPEC.md §9).
- Mirrors Kagi Proofread's UI and control set closely, including dark theme and native decorations disabled with a custom title-bar drag region.

## Capabilities and Constraints

Confirmed (SPEC.md, README.md, AGENTS.md):

- Goals: paste → corrected text + itemized corrections with per-correction accept/reject; fully offline except the configured LLM endpoint; linter results < 200 ms while typing; Basic/Standard/Best modes mirroring Kagi; small, hackable codebase; plain-file config.
- Non-goals (v1): TTS, dictation, on-screen keyboard; cloud providers, accounts, sync, telemetry; languages other than English (language field designed to extend).
- Pipeline: Stage A deterministic lint (Harper + Vale, always runs) → Stage B LLM rewrite (skipped in Basic) → Stage C word-level diff into corrections → Stage D explanation pass (Standard/Best) → Stage E verification (Best). Analysis tabs: repetition, statistics, readability, voice — local/pure Rust, LLM only for readability/tone/style on demand.
- Constraints: UTF-16 code-unit offsets across the Rust/JS boundary; SPEC.md is the single source of truth (MUST/SHOULD language is binding); prompt text lives in one file with snapshot tests; prefer small pure functions in `diff.rs` and `analysis/*`; Markdown/exception: ask before adding dependencies > ~5 MB or any needing network at runtime; no hardcoded model names or ports outside first-run defaults.
- Acceptance fixtures and grading corpus live in `samples/` (sample1–3 with expected outputs; readability corpus with `kagi.csv`).
- Packaging targets: AppImage and Arch PKGBUILD.

Undecided / open (not confirmed):

- Whether to ever ship beyond the owner's own machine (distribution scope).
- Whether Vale rule packages beyond the shipped `LocalProof` style will be bundled or user-synced.

## Brand Commitments

- Name: "Proofread" — SPEC.md titles the project "Local Proofread"; the shipped binary, package (`proofread`), AppImage and desktop entry are `proofread`; bundle identifier `dev.localproofread.app`. There is no separate "Local Proofread" brand asset; treat "Proofread" as the product name.
- SPEC.md is the binding reference for behavior and layout; where SPEC says MUST, it is binding.
- Kagi Proofread is the explicit reference for controls, layout and "Kagi's look" (preset popover top part, correction cards, segmented Basic/Standard/Best control). Reproduce faithfully; do not reimagine.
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
2. Kagi parity where it exists: reproduce the proven workflow and controls rather than inventing new ones.
3. Deterministic first: linters and pure-code analysis carry the baseline; the LLM adds rewrite, not truth.
4. Small and hackable: plain-file config, readable code, minimal dependencies.
5. Fast feedback: deterministic results in under 200 ms; the LLM streams; nothing blocks what doesn't need it.

## Accessibility & Inclusion

- Committed: full keyboard operation with documented shortcuts (Ctrl+Enter, Ctrl+Shift+V/C, Alt+1/2/3, Ctrl+,, Esc); light/dark via system theme (SPEC.md §9).
- Not established: a formal accessibility standard (WCAG target), screen-reader support, or contrast audit. Treat as open; flag before claiming compliance.
