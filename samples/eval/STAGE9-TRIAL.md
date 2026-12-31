# Stage 9 live trial report (LanguageTool 6.8 + GECToR + Gemma 4 26B + `d3:mini`)

Recorded 2026-12-31 against the Stage 7 baseline (`samples/eval/BASELINE-V2.md`).

## Setup

- **LanguageTool**: `docker.io/erikvl87/languagetool` (LanguageTool 6.8, default image without optional 8 GB n-gram dataset) on `http://127.0.0.1:8010/v2/check` (`language=en-GB`, `level=default`).
- **GECToR**: `gotutiyan/gector-roberta-base-5k` (`gector==1.2.0`) running on AMD ROCm GPU (`torch 2.12.0+rocm7.2`) in an isolated `/tmp/gector-trial/.venv`.
- **Decision tie-breaker**: `d3:mini` on FastFlowLM (`http://127.0.0.1:52626/v1/systemone`, `"type": "choice"`).
- **Reference outputs**: Stage 7 `gemma4-it:26b-a4b` guarded outputs in `samples/eval/out/stage7-long/` + `samples/eval/essay.kagi2.txt`.

---

## 1. Track A — Self-hosted LanguageTool 6.8 (alone & with `d3:mini`)

### Latency & findings on long samples

| Sample | Steady-state latency | Total LT | Substantive LT | LT disagreements vs. Gemma |
| --- | ---: | ---: | ---: | ---: |
| `aif.txt` (146 w) | 98–237 ms | 0 | 0 | 0 |
| `gadfly.txt` (128 w) | 58–108 ms | 0 | 0 | 0 |
| `cheese.txt` (559 w) | 297–430 ms | 16 | 13 | 0 |
| `spoon.txt` (866 w) | 248–418 ms | 7 | 2 | 1 |
| `essay.txt` (4,579 w) | 1,470–1,986 ms | 97 | 75 | 4 |

### Confusables & Stage 8 `d3:mini` adjudication on real LT catches

- **Without the optional 8 GB n-gram dataset**, LanguageTool caught 2/5 targeted confusable tests (`it’ve` → `it has` via `HE_VE`, and `meat` via `PRP_MD_NN` — though it guessed `beat` instead of `meet`) and missed `principle`/`principal`, `complement`/`compliment`, and `went to shop buy`.
- **Combined with `d3:mini` Stage 8 adjudication** (threshold `p(linter) >= 0.70`, starts rejected as optional):

| Case | Truth | LT suggestion | `d3:mini` verdict | `p(orig)` | `p(lint)` | Result |
| --- | --- | --- | --- | ---: | ---: | --- |
| `spoon.txt` `knickknacks` | True catch (UK) | `knick-knacks` | `SURF` (`linter`) | 0.236 | 0.764 | **Caught Gemma miss** |
| `essay.txt` `stand outs` | True catch | `stand-outs` | `SURF` (`linter`) | 0.071 | 0.929 | **Caught Gemma miss** |
| `confusable` `it’ve` | True catch | `it has` | `SURF` (`linter`) | 0.234 | 0.766 | **Beat Harper (`I've`)** |
| `confusable` `meat` | Bad LT guess | `beat` | `skip` (`original`) | 0.975 | 0.025 | **Filtered bad guess** |
| `essay.txt` `The Rats of Torbay is` | False positive (title) | `are` | `skip` (`original`) | 0.744 | 0.256 | **Filtered FP** |
| `essay.txt` `The Rats of Torbay has` | False positive (title) | `have` | `SURF` (`linter`) | 0.069 | 0.931 | 1 FP (starts rejected) |

**Verdict (Track A)**: Keep LanguageTool **opt-in (off by default)** as shipped in Stage 9. It is fast (~1.5 s on 4,579 words without n-grams, ~2.9 s with n-grams on SSD), quiet on clean prose (`0` hits on `aif`/`gadfly`), and when paired with Stage 8 `d3:mini` catches real UK hyphenation/compound/grammar misses (`knick-knacks`, `stand-outs`, `it has`) while filtering most bad guesses.

### Live verification with English n-grams (`ngrams-en-20150817.zip` mounted via Podman Quadlet)

Mounted extracted English n-grams (`~/.local/share/languagetool/ngrams/en/{1,2,3}grams`) read-only into `docker.io/erikvl87/languagetool` via `packaging/languagetool/languagetool.container` (`127.0.0.1:8010`, `Java_Xms=512m`, `Java_Xmx=2g`):

- **Probe**: `Connected to LanguageTool 6.8 (ngrams_active=Some(true))` (`CONFUSION_RULE_BREAKS_BRAKES` fired live).
- **Real-word confusable suite (10 cases)**: **8/10 caught** (`breaks → brakes`, `loose → lose`, `effect → affect`, `desert → dessert`, `aloud → allowed`, `weather → whether`, `stationary → stationery`, `passed → past`; missed `their → there` in `"over their yesterday"` and `cite → site` in `"construction cite"`).
- **5 long samples with n-grams active (zero extra false positives vs. stock LT)**:
  - `aif.txt`: `0` findings (`169 ms`)
  - `gadfly.txt`: `0` findings (`144 ms`)
  - `cheese.txt`: `16` total / `13` substantive (`533 ms`)
  - `spoon.txt`: `7` total / `2` substantive (`592 ms`)
  - `essay.txt` (4,579 w): `97` total / `75` substantive (`2,932 ms`)

---

## 2. Track B — GECToR (`gector-roberta-base-5k`) alone & combined with LT + `d3:mini`

### Short cases (13 cases)

- `high-recall (keep=0.0, min_err=0.0)` and `balanced (keep=0.1, min_err=0.5)`: `TP=7, FP=0, TN=6, FN=0` (~2.0–2.3 s).
- `high-prec (keep=0.2, min_err=0.65)`: `TP=6, FP=0, TN=6, FN=1` (~1.9 s).
- Even when flagging the right short cases, GECToR's proposed edits were substantially weaker than Gemma 4 26B (`tiths is a sentence.` → `It is a sentence.`; `big teset. im curious...` → `Big ticket 'm curious...`; `We will meat at noon tomorrow` → `We will meat at noon tomorrow .`).

### Long samples — Role 1 (Pre-scanner / Sentence Router)

| Sample | Sentences | GECToR `high-recall` latency | GECToR flagged / speedup | GECToR Gemma recall | LT Gemma recall | **Union (GECToR ∪ LT)** flagged / speedup | **Union** Gemma recall |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `aif.txt` | 8 | 1,123 ms | 3 (2.67×) | 1/1 (100.0%) | 0.0% | 3 (2.67×) | 100.0% |
| `cheese.txt` | 41 | 6,388 ms | 7 (5.86×) | 1/6 (16.7%) | 16.7% | 17 (2.41×) | 33.3% |
| `gadfly.txt` | 8 | 1,241 ms | 0 (8.00×) | 0/0 (100.0%) | 100.0% | 0 (8.00×) | 100.0% |
| `spoon.txt` | 42 | 6,676 ms | 10 (4.20×) | 1/10 (10.0%) | 0.0% | 11 (3.82×) | 10.0% |
| `essay.txt` | 172 | **24,908 ms** | 51 (3.37×) | **33/81 (40.7%)** *(Kagi2: 34.2%)* | 42.0% | 86 (2.00×) | **65.4%** |

- At `balanced (keep=0.1, min_err=0.5)`: `essay.txt` took 23.6 s with **27.2%** Gemma recall (Union: **58.0%**).
- At `high-prec (keep=0.2, min_err=0.65)`: `essay.txt` took 28.0 s with **18.5%** Gemma recall (Union: **54.3%**).

### Long samples — Role 2 (Second-opinion verifier + `d3:mini`)

Running GECToR (`high-prec`) extra catches on sentences Gemma left unchanged through `d3:mini`:
- `aif.txt`: 0/1 surfaced; `cheese.txt`: 0/1 surfaced; `gadfly.txt`: 0 extra.
- `spoon.txt`: 2/2 surfaced (including flattening literary past perfect `When I had arrived` → `When I arrived`).
- `essay.txt`: 4/5 surfaced — including **corrupting the article title twice** (`Today is a Last Day on Earth` → `Today is the Last Day on Earth`, `p = 0.939` and `0.920`) and an unnecessary article swap (`when the soldier` → `when a soldier`, `p = 0.863`).

**Verdict (Track B)**: **Do not integrate GECToR into `src-tauri/`.**
1. **Fails Role 1 (Router)**: ~25 s on `essay.txt` (50× slower than the `< 500 ms` target) and misses **59%** of Gemma's real edits (`35%` even when combined with LanguageTool) because GECToR is trained for ESL grammatical errors, not native copy-editing.
2. **Fails Role 2 (Verifier)**: Produces weaker replacements than Gemma 4 26B and introduces title/voice regressions that even `d3:mini` accepts.
