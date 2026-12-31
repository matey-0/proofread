# Self-hosted LanguageTool (with English n-grams)

Proofread supports an **optional, strictly local** [LanguageTool](https://languagetool.org) server (`language=en-GB`, off by default).

- **Privacy**: Proofread blocks public cloud URLs (`languagetool.org`, `languagetoolplus.com`) in code, and the templates below bind strictly to `127.0.0.1:8010` so your text never leaves your machine.
- **Role in the pipeline**: LanguageTool runs for input-box underlines, Stage E post-edit verification, and Stage 8 `d3:mini` disagreement adjudication. It is **never** injected into Gemma's rewrite prompt.
- **Why add English n-grams**: Without n-grams, LanguageTool uses deterministic grammar/spelling rules only. Adding the official English n-gram index enables statistical real-word confusion detection (`meat`/`meet`, `principle`/`principal`, `complement`/`compliment`, `brakes`/`breaks`, `affect`/`effect`, `their`/`there`, etc.), filling Harper's main blind spot.

## What gets downloaded & where it lives

| Item | Size | Location on disk |
| --- | --- | --- |
| Container image (`docker.io/erikvl87/languagetool:latest`) | ~600 MB | Local Podman / Docker image storage |
| English n-gram archive (`ngrams-en-20150817.zip`) | ~8.3 GB download (removed after unzip) | `$XDG_DATA_HOME/languagetool/` |
| Extracted English n-gram Lucene index (`en/{1,2,3}grams`) | ~14 GB (SSD recommended) | `$XDG_DATA_HOME/languagetool/ngrams/` *(default: `~/.local/share/languagetool/ngrams/`)* |
| Optional systemd user Quadlet | < 1 KB | `~/.config/containers/systemd/languagetool.container` |

RAM usage with `Java_Xmx=2g` is roughly 1–2 GB while active; idle CPU is near zero.

## Setup (fish shell)

### 1. Download and extract English n-grams

```fish
fish packaging/languagetool/setup-ngrams.fish
```

### 2. Start the local LanguageTool server

**Option A — Podman Quadlet (recommended on Arch / systemd Linux):**

```fish
mkdir -p ~/.config/containers/systemd
cp packaging/languagetool/languagetool.container ~/.config/containers/systemd/
systemctl --user daemon-reload
systemctl --user start languagetool
```

*(Quadlets with `[Install] WantedBy=default.target` auto-start on login after `daemon-reload` — no `systemctl enable` needed.)*

*(If `$XDG_DATA_HOME` is customised away from `~/.local/share`, edit the `Volume=` line in `~/.config/containers/systemd/languagetool.container` to match.)*

**Option B — One-off Podman run:**

```fish
podman run --rm -p 127.0.0.1:8010:8010 \
  -e langtool_languageModel=/ngrams \
  -e Java_Xms=512m \
  -e Java_Xmx=2g \
  -v ~/.local/share/languagetool/ngrams:/ngrams:ro,Z \
  docker.io/erikvl87/languagetool
```

**Option C — Docker / Podman Compose:**

```fish
podman compose -f packaging/languagetool/compose.yaml up -d
# or: docker compose -f packaging/languagetool/compose.yaml up -d
```

### 3. Enable and verify in Proofread

1. Open **Settings** (`Ctrl+,`) → **LanguageTool (self-hosted)**.
2. Turn on **Use a local LanguageTool server** (default URL `http://localhost:8010`).
3. Click **Test** — Proofread checks both `/v2/check` and an n-gram confusion probe, reporting `LanguageTool 6.x (n-grams active) answered in … ms.` when n-grams are loaded.
4. Click **Save**.

## Removing everything cleanly

```fish
systemctl --user stop languagetool 2>/dev/null
rm -f ~/.config/containers/systemd/languagetool.container
systemctl --user daemon-reload
rm -rf ~/.local/share/languagetool
podman rmi docker.io/erikvl87/languagetool:latest
```
