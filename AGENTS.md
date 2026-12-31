# AGENTS.md

- Read SPEC.md before doing anything. Work one stage at a time (PLAN.md; summary in SPEC.md section 15) and stop after each.
- Proofread has one fixed proofreading behaviour: light-touch UK English with a local LLM. Do not reintroduce Basic/Standard/Best modes, presets, language selection, formality, reading level, writing style or correction level. The two-state `Fast | Thorough` pipeline depth toggle (`depth: "fast" | "thorough"`, defaulting to `"fast"`) controls only how many verification and second-look passes run on that same model and rules.
- Settings keep one proofreading provider/model, pipeline `depth` (`"fast"` | `"thorough"`), the optional decision model, optional local LanguageTool config, theme, context, Harper/Vale/grounding toggles, valePath and request timeout. Context and toggles live in the options popover; legacy settings and active preset context/toggles must keep migrating on load.
- Never send user text anywhere except the configured LLM endpoint.
- Do not hardcode model names or ports outside defaults.
- Keep prompt text in one file; any prompt change needs a snapshot test update.
- Prefer small pure functions in diff.rs and analysis/* with unit tests.
- Ask before adding dependencies larger than ~5 MB or any that need network at runtime.
- Shell snippets and dev commands use fish syntax.
- Whenever UI work is being done (Svelte UI, styling, layout, or user-facing copy), load BOTH the `impeccable` skill and the `human-guidelines` skill (`.opencode/skills/human-guidelines/SKILL.md`) and follow both while implementing.
