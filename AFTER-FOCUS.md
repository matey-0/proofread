# After FOCUS.md: extra checkers, only if they earn their place

Start only when every stage of FOCUS.md is done and committed.

## Rules

- All rules in FOCUS.md still apply. One stage at a time, then report and **stop**.
- Each addition has its own setting, off by default, and the app works without it.
- Everything runs on this machine. No public APIs.
- Check current official docs for APIs, packages and licences. Don't guess.
- Keep an addition only if the evaluation set shows it helps. I make that call.

## Stage 1: Harder test cases

- Add categories to `samples/eval/`: real-word mistakes (their/there, affect/effect, form/from), missing words, agreement across a long sentence, and correct but unusual writing that must not change.
- I will add examples from my own writing. Never invent text and present it as mine.
- Report errors caught, bad changes made and time per case, with 3 runs each. Save this as the new baseline.

## Stage 2: LanguageTool

- Support a self-hosted LanguageTool server at a configurable local URL, en-GB only, with a Test button. Document how to run it on Arch, including the optional n-gram data and its disk space.
- Treat findings like other linter findings: underlines, and hints the model may ignore. For possible spelling mistakes, send the flagged words without a suggested replacement.
- Merge duplicates with Harper and Vale, and never double-apply.
- A slow or stopped server must not delay or fail a proofread beyond a short timeout.
- Compare: off, on, and on with n-grams.

## Stage 3: Settle disagreements

- When a spelling finding's suggestions differ from the model's choice, ask the decision model to choose among those candidates and "leave as written", using the full sentence. Use its choice question type.
- A confident pick becomes the default. Otherwise keep the model's choice. Always list the other candidates on the card.
- Cap the calls per run, and keep it non-blocking and cancellable.
- Compare with it off and on, including `tiths is a sentence.`

## Stage 4: GECToR trial (experiment only)

- First, a standalone script in `experiments/`, not the app. Run a maintained GECToR model over the evaluation set and report what it catches that the current pipeline misses, what it wrongly changes, and how it handles UK spelling.
- Stop there. Integrate only if I ask.

## Stage 5: Voice history (not before 300 logged decisions)

- Check the number of entries in `feedback.jsonl`. If fewer than 300, stop.
- Retrieve a few similar past accept and reject decisions locally, and give them to the decision model as context.
- Test on logged decisions that were held back from retrieval. Compare agreement with my choices, with and without history.
