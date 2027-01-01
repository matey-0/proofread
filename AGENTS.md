# AGENTS.md

- Read SPEC.md before doing anything. Work one stage at a time (PLAN.md; summary in SPEC.md section 15) and stop after each.
- Proofread has one fixed proofreading behaviour: light-touch UK English with a local LLM. Do not reintroduce Basic/Standard/Best modes, Fast/Thorough toggles, presets, language selection, formality, reading level, writing style or correction level.
- Settings keep one proofreading provider/model, the optional decision model, optional local LanguageTool config, theme, context, Harper/Vale/grounding toggles, per-category protected-span toggles, valePath, chunkConcurrency and request timeout. Per-document context lives in the toolbar popover; linter toggles and all other configuration live in the tabbed Settings dialog; legacy settings and active preset context/toggles must keep migrating on load.
- Never send user text anywhere except the configured LLM endpoint.
- Do not hardcode model names or ports outside defaults.
- Keep prompt text in one file; any prompt change needs a snapshot test update.
- Prefer small pure functions in diff.rs and analysis/* with unit tests.
- Ask before adding dependencies larger than ~5 MB or any that need network at runtime.
- Shell snippets and dev commands use fish syntax.
- Whenever UI work is being done (Svelte UI, styling, layout, or user-facing copy), load BOTH the `impeccable` skill (`.agents/skills/impeccable/SKILL.md`) and the `human-guidelines` skill (`.agents/skills/human-guidelines/SKILL.md`) and follow both while implementing.
