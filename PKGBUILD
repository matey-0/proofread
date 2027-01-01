# Maintainer: Mateo Grgic
#
# Builds from a release source tarball placed next to this PKGBUILD. Commit the
# release tree first, then create the tarball with:
#   git archive --format=tar.gz \
#     --prefix=proofread-$pkgver/ \
#     -o proofread-$pkgver.tar.gz HEAD

pkgname=proofread
pkgver=0.3.10
pkgrel=1
pkgdesc="Local-first desktop proofreader with linters, local LLM and analytics"
arch=('x86_64' 'aarch64')
license=('MIT')
depends=('gtk3' 'webkit2gtk-4.1' 'librsvg')
optdepends=('vale: extra UK English style rules')
makedepends=('cargo' 'nodejs' 'pnpm')
source=("$pkgname-$pkgver.tar.gz")
sha256sums=('SKIP')

build() {
  cd "$srcdir/$pkgname-$pkgver"
  pnpm install --frozen-lockfile
  pnpm tauri build --no-bundle
}

package() {
  cd "$srcdir/$pkgname-$pkgver"
  install -Dm755 "${CARGO_TARGET_DIR:-src-tauri/target}/release/proofread" \
    "$pkgdir/usr/bin/proofread"
  install -Dm644 "packaging/proofread.desktop" \
    "$pkgdir/usr/share/applications/proofread.desktop"
  install -Dm644 "src-tauri/icons/32x32.png" \
    "$pkgdir/usr/share/icons/hicolor/32x32/apps/proofread.png"
  install -Dm644 "src-tauri/icons/128x128.png" \
    "$pkgdir/usr/share/icons/hicolor/128x128/apps/proofread.png"
  install -Dm644 "src-tauri/icons/128x128@2x.png" \
    "$pkgdir/usr/share/icons/hicolor/256x256/apps/proofread.png"
  install -Dm644 "src-tauri/icons/icon.png" \
    "$pkgdir/usr/share/icons/hicolor/512x512/apps/proofread.png"
}
