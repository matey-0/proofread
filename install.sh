#!/usr/bin/sh
set -eu

is_arch_compatible() {
  if [ -r /etc/os-release ]; then
    . /etc/os-release
    case "${ID:-} ${ID_LIKE:-}" in
      *arch*) ;;
      *) return 1 ;;
    esac
  elif [ ! -e /etc/arch-release ]; then
    return 1
  fi

  command -v pacman >/dev/null 2>&1 && command -v makepkg >/dev/null 2>&1
}

if ! is_arch_compatible; then
  echo "this script requires Arch Linux or an Arch-like distribution" >&2
  exit 1
fi

pkgver=$(awk -F= '/^pkgver=/{print $2; exit}' PKGBUILD)
workdir=$(mktemp -d "${TMPDIR:-/tmp}/proofread-pkg.XXXXXX")
trap 'rm -rf "$workdir"' EXIT

cp PKGBUILD "$workdir/"

git archive --format=tar.gz \
  --prefix="proofread-${pkgver}/" \
  -o "$workdir/proofread-${pkgver}.tar.gz" HEAD

(cd "$workdir" && makepkg -sic --noconfirm)
