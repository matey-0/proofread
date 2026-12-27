#!/bin/sh
set -eu

usage() {
  echo "usage: ./bump.sh VER" >&2
  exit 1
}

[ "$#" -eq 1 ] || usage

VER="$1"
case "$VER" in
  [0-9]*.[0-9]*.[0-9]*) ;;
  *) usage ;;
esac

# Always operate on the repo root, regardless of where the script is invoked from.
cd "$(dirname "$0")"

# Current version, read from package.json.
OLD=$(sed -n 's/.*"version": "\([^"]*\)".*/\1/p' package.json | head -n 1)

if [ -z "$OLD" ]; then
  echo "bump.sh: cannot read current version from package.json" >&2
  exit 1
fi

if [ "$OLD" = "$VER" ]; then
  echo "version already $VER" >&2
  exit 0
fi

# package.json
sed -i "s/\"version\": \"$OLD\"/\"version\": \"$VER\"/" package.json

# src-tauri/Cargo.toml (package version line only; dependency versions are quoted differently)
sed -i "s/^version = \"$OLD\"$/version = \"$VER\"/" src-tauri/Cargo.toml

# src-tauri/tauri.conf.json
sed -i "s/\"version\": \"$OLD\"/\"version\": \"$VER\"/" src-tauri/tauri.conf.json

# PKGBUILD
sed -i "s/^pkgver=$OLD$/pkgver=$VER/" PKGBUILD

# src-tauri/Cargo.lock: only the proofread package's version. Dependency
# versions in the lockfile must not be touched.
sed -i '/^name = "proofread"$/ { n; s/^version = .*/version = "'$VER'"/; }' src-tauri/Cargo.lock

echo "bumped version: $OLD -> $VER"
