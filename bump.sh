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

AUR_DIR="aur-proofread"

# Guard: require clean working trees and ensure the tag doesn't already exist.
if [ -n "$(git status --porcelain)" ]; then
  echo "bump.sh: working tree is not clean; commit or stash changes first" >&2
  exit 1
fi

if [ -d "$AUR_DIR/.git" ] && [ -n "$(git -C "$AUR_DIR" status --porcelain)" ]; then
  echo "bump.sh: $AUR_DIR working tree is not clean; commit or stash changes first" >&2
  exit 1
fi

TAG="v$VER"
if git rev-parse -q --verify "refs/tags/$TAG" >/dev/null; then
  echo "bump.sh: tag $TAG already exists" >&2
  exit 1
fi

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

# PKGBUILD (also reset pkgrel to 1 on a new upstream version)
sed -i "s/^pkgver=$OLD$/pkgver=$VER/" PKGBUILD
sed -i "s/^pkgrel=.*/pkgrel=1/" PKGBUILD

# src-tauri/Cargo.lock: only the proofread package's version. Dependency
# versions in the lockfile must not be touched.
sed -i '/^name = "proofread"$/ { n; s/^version = .*/version = "'$VER'"/; }' src-tauri/Cargo.lock

git add package.json src-tauri/Cargo.toml src-tauri/tauri.conf.json PKGBUILD src-tauri/Cargo.lock
git commit -m "chore: release $TAG"
git tag -a "$TAG" -m "$TAG"
git push origin HEAD "$TAG"

echo "bumped, tagged, and pushed: $OLD -> $VER ($TAG)"

# Update and push the AUR package (after GitHub tag is live so updpkgsums can fetch it).
if [ -d "$AUR_DIR/.git" ]; then
  (
    cd "$AUR_DIR"
    sed -i "s/^pkgver=.*/pkgver=$VER/" PKGBUILD
    sed -i "s/^pkgrel=.*/pkgrel=1/" PKGBUILD
    updpkgsums
    makepkg --printsrcinfo > .SRCINFO
    git add PKGBUILD .SRCINFO
    git commit -m "Update to $VER"
    git push
  )
  echo "updated and pushed AUR package: $VER"
else
  echo "bump.sh: $AUR_DIR not found; skipped AUR push" >&2
fi
