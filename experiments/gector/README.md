# Stage 9 standalone evaluation harnesses (LanguageTool & GECToR)

Both trials stay strictly local/offline and live outside `src-tauri/` until a model beats the Stage 7 baseline (`samples/eval/BASELINE-V2.md`).

## Track A — Self-hosted LanguageTool benchmark

Start a local LanguageTool container (never use the public cloud API; the app blocks `languagetool.org` / `languagetoolplus.com`):

```fish
podman run --rm -p 8010:8010 erikvl87/languagetool
```

Then run the opt-in Rust benchmark across confusables (`meat`/`meet`, `principle`/`principal`, `complement`/`compliment`, `it’ve`) and the 5 Stage 7 long samples:

```fish
cargo test --manifest-path src-tauri/Cargo.toml --test languagetool_eval -- --ignored --nocapture
```

## Track B — GECToR standalone trial

Run any local GECToR HTTP server exposing `POST http://localhost:8020/check` accepting `{"sentences": [...]}` and returning `{"results": [{"sentence": ..., "corrected": ..., "changed": ...}]}` (or `{"corrected": [...]}`), then evaluate both roles (pre-scanner/router and second-opinion verifier) against Stage 7 Gemma outputs and `essay.kagi2.txt`:

```fish
python3 experiments/gector/eval_gector.py --adapter http --url http://localhost:8020/check
```

Run the harness unit tests (no model download required):

```fish
python3 -m unittest discover -s experiments/gector -p "test_*.py"
```
