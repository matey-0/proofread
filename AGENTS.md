# AGENTS.md

- Read SPEC.md before doing anything. Work one milestone at a time (section 15) and stop after each.
- Never send user text anywhere except the configured LLM endpoint.
- Do not hardcode model names or ports outside defaults.
- Keep prompt text in one file; any prompt change needs a snapshot test update.
- Prefer small pure functions in diff.rs and analysis/* with unit tests.
- Ask before adding dependencies larger than ~5 MB or any that need network at runtime.
- Shell snippets and dev commands use fish syntax.
- Whenever UI work is being done (Svelte UI, styling, layout, or user-facing copy), load BOTH the `impeccable` skill and the `human-guidelines` skill (`.opencode/skills/human-guidelines/SKILL.md`) and follow both while implementing.
