# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

Tauri v2 desktop shell (webview); not a native toolkit UI. Targets Linux, Wayland first with X11 required to work.

## Users

Primary: the author, using the app as a personal, private proofreader for their own writing on a local Linux machine.

Secondary (planned, not yet shipped): other Linux desktop users who want a private, local alternative to an online proofreading service. Distribution is anticipated via AppImage and a PKGBUILD.

## Product Purpose

A local-first desktop clone of Kagi Proofread. Paste text, get a corrected version plus an itemised list of corrections, each individually acceptable or rejectable. Success is the full Kagi-style paste → proofread → review-diff loop working offline on the user's own machine, with linter feedback in under ~200 ms and the LLM pass streaming.

## Positioning

Both halves are binding, and neither is negotiable without explicit user approval:

1. **Fully local and private.** Deterministic linters run in-process; the only network traffic is to a user-configured localhost (or LAN) OpenAI-compatible LLM endpoint. No accounts, no cloud, no telemetry, no third-party services.
2. **Faithful Kagi Proofread parity.** Same workflow and controls as Kagi Proofread: language, formality, reading level, writing style, correction level, free-text context, and the Basic / Standard / Best modes.

A neighboring product cannot truthfully copy both: cloud tools can match the controls but not the local-first privacy guarantee; generic local editors can match the privacy but not the Kagi workflow.

## Operating Context

Desktop Linux writing workflow (Arch/CachyOS, Wayland first, X11 must work). The user runs one or more local OpenAI-compatible LLM servers (ollama, llama.cpp, flm) and picks models per mode. The app is invoked as a native window, not a browser tab. Development and packaging on the same machine; SPEC.md is the working agreement between the author and the implementing agent.

## Capabilities and Constraints

Confirmed (from SPEC.md and the implemented codebase):

- Deterministic lint stage always runs, in-process (Harper) plus Vale when installed; Works with no LLM server running (Basic mode).
- LLM rewrite stage via user-configured OpenAI-compatible endpoint; Basic (no LLM) / Standard / Best modes; Standard/Best add the explanation pass; Best adds a post-check verification pass.
- Controls: language (en-GB/US/CA/AU), formality, reading level (Std/A1–C2), writing style, correction level (light/standard/comprehensive), 500-char free-text context, linter grounding toggle.
- Corrections are individually acceptable/rejectable; reject-all returns the original byte-for-byte; output rebuilt from original-offset hunks, never by mutating offsets.
- Config is plain JSON in `~/.config/local-proofread/`; models are never hardcoded except first-run defaults; the first run queries `GET /v1/models`.
- Offline only: the only network traffic is to the configured endpoint. User text is never sent anywhere else.
- English only in v1 (language field designed to admit more later). No TTS, dictation, or on-screen keyboard.
- UTF-16 code-unit offsets across the Rust/JS boundary; offset conversion is centralised and unit-tested.
- Non-goals (v1): TTS/dictation/keyboard icons, cloud providers, accounts, sync, telemetry, non-English languages.

Undecided / open:

- Public distribution timing and audience beyond the author (AppImage/PKGBUILD packaging exists but no release has shipped).
- Any accessibility standard beyond what SPEC.md already implies (see Accessibility & Inclusion).

## Brand Commitments

- Name: Local Proofread. App ID/binary: `local-proofread`.
- SPEC.md is the binding product and behaviour reference; Kagi Proofread is the explicit reference product being cloned (its UI is the baseline for the preset popover and overall layout).
- No separate brand identity exists; the incumbent dark UI (system font stack, flat surfaces, single blue accent) is the de facto identity. Do not invent a logo, palette or new brand unprompted.
- Voice: plain, functional, no marketing language.

## Evidence on Hand

- `SPEC.md` — source of truth for behaviour, modes, prompts, analysis formulas, milestones.
- `README.md` — dev/packaging overview.
- `samples/` — real fixtures and outputs (`sample1..3.*`, `readability/` with readability-scored texts used for evaluation).
- `packaging/local-proofread.desktop`, `PKGBUILD`, `static/favicon.png` — packaging assets.
- Implemented codebase (Tauri v2, Svelte 5, Rust; milestones 1–5 implemented per git history).
- Absences (do not fabricate): no user research, no testimonials, no press, no usage analytics, no accessibility audit, no logo/brand assets beyond the favicon.

## Product Principles

1. **Local-first, always.** Every feature works without network except the user-configured LLM endpoint; deterministic value is never gated behind the model.
2. **Kagi parity where the spec defines it.** Match the reference workflow and controls rather than inventing new interaction models.
3. **User text stays on the machine.** No telemetry, no cloud fallbacks, no silent network.
4. **Plain files, small hackable codebase.** Config is human-readable JSON; prefer small pure functions with unit tests in the high-risk logic (diff, analysis).
5. **Honest degradation.** Missing Vale binary, failed LLM pass, no server — each produces clear UI state and falls back (e.g. local formula tagged "estimate"), never a crash.

## Accessibility & Inclusion

No specific standard or user need was established. In practice: full keyboard shortcuts are part of the spec (Ctrl+Enter, Ctrl+Shift+V/C, Alt+1/2/3, Ctrl+,, Esc), the theme follows the system light/dark preference, and body text uses a large readable size in the editor. Treat WCAG AA contrast and keyboard operability as the baseline when touching UI; do not invent stricter commitments without user sign-off.
