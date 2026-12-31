#!/usr/bin/env fish
# Download and extract LanguageTool's official English n-gram dataset
# (ngrams-en-20150817.zip, ~8.3 GB download / ~14 GB extracted) into
# $XDG_DATA_HOME/languagetool/ngrams (default: ~/.local/share/languagetool/ngrams).
#
# Run with --yes to skip the confirmation prompt.

set -l data_root (set -q XDG_DATA_HOME; and echo $XDG_DATA_HOME; or echo "$HOME/.local/share")
set -l base_dir "$data_root/languagetool"
set -l ngrams_dir "$base_dir/ngrams"
set -l zip_path "$base_dir/ngrams-en-20150817.zip"
set -l url "https://languagetool.org/download/ngram-data/ngrams-en-20150817.zip"

echo "LanguageTool English n-grams setup"
echo "  Source URL:    $url"
echo "  Download size: ~8.3 GB (deleted after extraction)"
echo "  Extracted:     ~14 GB (SSD strongly recommended)"
echo "  Target dir:    $ngrams_dir/en/{1grams,2grams,3grams}"
echo ""

if test -d "$ngrams_dir/en/3grams"
    echo "English n-grams already appear to be extracted at $ngrams_dir/en."
    exit 0
end

if not contains -- --yes $argv
    read -l -P "Proceed with downloading ~8.3 GB? [y/N] " confirm
    if not string match -qi 'y*' -- $confirm
        echo "Aborted."
        exit 0
    end
end

for tool in unzip
    if not command -q $tool
        echo "Error: '$tool' is required but not found on PATH." >&2
        exit 1
    end
end

mkdir -p "$ngrams_dir"
or exit 1

echo "Downloading $url ..."
if command -q aria2c
    aria2c -c -x 8 -s 8 -d "$base_dir" -o (basename "$zip_path") "$url"
    or exit 1
else if command -q curl
    curl --http1.1 -fL -C - --retry 20 --retry-all-errors --speed-limit 10240 --speed-time 30 "$url" -o "$zip_path"
    or exit 1
else if command -q wget
    wget -c --tries=20 --read-timeout=30 "$url" -O "$zip_path"
    or exit 1
else
    echo "Error: one of 'aria2c', 'curl', or 'wget' is required." >&2
    exit 1
end

echo "Extracting to $ngrams_dir ..."
unzip -q -o "$zip_path" -d "$ngrams_dir"
or exit 1

rm -f "$zip_path"

if not test -d "$ngrams_dir/en/3grams"
    echo "Warning: expected $ngrams_dir/en/3grams after extraction; please check $ngrams_dir." >&2
    exit 1
end

echo ""
echo "Done. English n-grams installed in: $ngrams_dir/en"
echo ""
echo "Next steps (Podman Quadlet on Arch / systemd):"
echo "  mkdir -p ~/.config/containers/systemd"
echo "  cp packaging/languagetool/languagetool.container ~/.config/containers/systemd/"
echo "  systemctl --user daemon-reload"
echo "  systemctl --user start languagetool"
echo ""
echo "Or run once without systemd:"
echo "  podman run --rm -p 127.0.0.1:8010:8010 -e langtool_languageModel=/ngrams -e Java_Xms=512m -e Java_Xmx=2g -v $ngrams_dir:/ngrams:ro,Z docker.io/erikvl87/languagetool"
