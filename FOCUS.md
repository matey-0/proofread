# Focus: one excellent proofreading mode

Proofread is no longer a Kagi clone. It does one job: **light-touch proofreading of UK English with a local LLM, without changing the author's voice.**

## Rules for every stage

- Do one stage, run `cargo test`, `pnpm test:unit` and `pnpm check`, commit, report and **stop**.
- Check the code before assuming a feature exists. Say what you found.
- Update SPEC.md, PRODUCT.md, AGENTS.md and README.md to match.
- Keep UTF-16 offsets, byte-exact reject-all, manual accept/reject choices and offline behaviour.
- Never put sample or fixture text into a model prompt.
- Fix general causes. No word lists or special cases aimed at one failing example.

## Stage 1: Remove what isn't used

Behave as today's Best + Light + en-GB, with no way to choose otherwise.

- Remove the Basic/Standard/Best selector and its shortcuts, the language selector, formality, reading level, writing style, correction level and presets.
- Remove the code, prompt fragments, settings and tests that only served them, including Basic-mode corrections.
- Settings keeps one proofreading provider and model, the optional decision model, the theme, and the Harper, Vale and grounding toggles.
- Keep the context box (500 characters), reachable from the sliders button. Migrate the active preset's context and toggles so nothing is lost.
- The decision check keeps only its Light rules.
- Keep the Corrections, Style, Repetition and Statistics tabs.
- If the LLM is unreachable, keep linter underlines and show a clear error.
- Old settings files must still load.

## Stage 2: An evaluation set, before changing behaviour

- Add an opt-in runner over `samples/eval/` that uses the real pipeline (linters, grounding, model, diff, decision check if enabled).
- Each case has an input and either acceptable outputs or "must not change". Judge the text as shown by default, after automatic rejections.
- Run each case 3 times and report pass counts, not one pass/fail.
- Start with:
  - `tiths is a sentence.` -> `This is a sentence.`
  - `tiths is a sentince` -> `This is a sentence.`
  - `big teset i ama curious if this works well or not` -> must contain `Big test`, `I am`
  - `We will meat at noon tomorrow` -> `We will meet at noon tomorrow.`
  - `We bought apples, pears, plums.` -> must not change
  - `No fuss. No drama. Just the work.` -> must not change
- Use any `samples/eval/*.txt` I add as "must not change" cases.
- Record a baseline and show it to me.

## Stage 3: Stop linter guesses from steering the model

Bug: `tiths is a sentince` became `Tithes is a sentence.` The expected result is `This is a sentence.`

- First confirm the cause: run it with grounding on and off, and report exactly what Harper suggested and what the prompt contained.
- For spelling findings, ground the model with the flagged word only, **not** a suggested replacement. Tell it to infer the intended word from the whole sentence, and that it may be a mistyping of a common word.
- Treat other linter findings as hints it may ignore.
- On spelling cards, offer the model's choice and Harper's suggestions as alternatives I can pick.
- Compare the whole evaluation set with the baseline. If anything got worse, report it instead of piling on prompt rules.

## Stage 4: Deterministic guards

- After the diff, any change that alters a URL, email address, number, or backticked or fenced code starts rejected, tagged "protected". Keep the card.
- Over-editing warning: count words added, removed or swapped, ignoring capitalisation, punctuation and small-edit typo fixes. Above 10% of the text (minimum 3 words), show a warning. No automatic retry.
- If a change introduces a new Harper or Vale finding that the original didn't have, start it rejected with a warning chip.

## Stage 5: Consistency notes and a feedback log

- Add local checks for the same term written with different capitalisation (`WebSocket`/`Websocket`) or hyphenation (`email`/`e-mail`). Ignore sentence-start capitals. Show them in the Style tab as notes and never auto-change text.
- Add a setting, off by default, that logs my explicit accept and reject clicks to `~/.config/proofread/feedback.jsonl` with the original sentence, the change and the decision score. Say in the setting that it stores my text. Add a button to delete the log.
