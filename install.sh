#!/usr/bin/sh
set -eu

pkgver=$(awk -F= '/^pkgver=/{print $2; exit}' PKGBUILD)
workdir="/tmp/proofread-pkg"

rm -rf "$workdir"
mkdir -p "$workdir"
cp PKGBUILD "$workdir/"

git archive --format=tar.gz \
  --prefix="local-proofread-${pkgver}/" \
  -o "$workdir/local-proofread-${pkgver}.tar.gz" HEAD

(cd "$workdir" && makepkg -si --noconfirm)
