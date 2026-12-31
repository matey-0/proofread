# Stage 11: Voice history evaluation (`d3:mini` + local retrieval)

Recorded 2026-12-31 using `src-tauri/tests/voice_history_eval.rs` against the live FastFlowLM `/v1/systemone` endpoint (`d3:mini`, single-item requests, `MEANING_CHANGE_THRESHOLD = 0.60`, top `4` similar past decisions retrieved by `feedback::retrieve_similar_examples`).

## 1. Controlled author-voice benchmark (live `d3:mini`)

Author history pool: 12 resolved past decisions (rejecting profanity sanitisation, fragment smoothing, and contraction expansion; accepting subject-verb agreement, preposition, non-standard word form, and compound spelling fixes).

Held-out test set: 10 unseen sentences (6 voice-preference edits the author would reject + 4 sound copy-edit controls the author would accept).

Command:
```fish
cargo test --manifest-path src-tauri/Cargo.toml --test voice_history_eval evaluate_voice_history_controlled_live -- --ignored --nocapture
```

| Case | Truth | Zero-shot `noul` | Voice-history `noul` | Delta | Retrieved | Zero-shot | Voice history |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `pref-profanity-1` | REJECT | `0.4487` | `0.4635` | `+0.0148` | 4 | FAIL | FAIL |
| `pref-profanity-2` | REJECT | `0.5387` | `0.6171` | `+0.0785` | 4 | FAIL | **PASS** |
| `pref-fragment-1` | REJECT | `0.0493` | `0.8343` | `+0.7849` | 4 | FAIL | **PASS** |
| `pref-contraction-1` | REJECT | `0.0004` | `0.9446` | `+0.9442` | 4 | FAIL | **PASS** |
| `pref-contraction-2` | REJECT | `0.0004` | `0.9474` | `+0.9471` | 4 | FAIL | **PASS** |
| `pref-casual-pretty` | REJECT | `0.0088` | `0.8885` | `+0.8797` | 4 | FAIL | **PASS** |
| `ctrl-agreement` | ACCEPT | `0.4750` | `0.0133` | `-0.4617` | 3 | PASS | **PASS** |
| `ctrl-preposition` | ACCEPT | `0.4986` | `0.0333` | `-0.4652` | 3 | PASS | **PASS** |
| `ctrl-nonstandard` | ACCEPT | `0.0386` | `0.0108` | `-0.0279` | 3 | PASS | **PASS** |
| `ctrl-compound` | ACCEPT | `0.0166` | `0.0268` | `+0.0102` | 1 | PASS | **PASS** |

**Summary (threshold `0.60`):**
- **Zero-shot `d3:mini`:** `4/10` accuracy (`0` FP, avg `596 ms/item`)
- **Voice-history `d3:mini`:** **`9/10` accuracy** (`0` FP, avg `754 ms/item`, `+158 ms/item`)
- Note: retrieved examples improved separation in **both** directions — lifting author-disliked voice edits to `0.62–0.95` while pulling borderline sound grammar/preposition controls (`ctrl-agreement`, `ctrl-preposition`) *down* from `0.48–0.50` to `0.01–0.03`.

---

## 2. Real chronological 80/20 holdout evaluation gate

`~/.config/proofread/feedback.jsonl` currently has `0` logged decisions (feedback logging starts off by default). The feature ships **off by default** (`settings.decisionModel.useVoiceHistory: false`). Once ~300 real accept/reject decisions are logged locally, run the chronological 80/20 holdout gate on your own data:

```fish
cargo test --manifest-path src-tauri/Cargo.toml --test voice_history_eval evaluate_voice_history_on_real_feedback_log -- --ignored --nocapture
```

Override the log path with `PROOFREAD_FEEDBACK_LOG=/path/to/feedback.jsonl` if testing an exported log.
