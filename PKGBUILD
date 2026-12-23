# Maintainer: Mateo Grgic
#
# Builds from a release source tarball placed next to this PKGBUILD. Commit the
# release tree first, then create the tarball with:
#   git archive --format=tar.gz \
#     --prefix=local-proofread-$pkgver/ \
#     -o local-proofread-$pkgver.tar.gz HEAD

pkgname=local-proofread
pkgver=0.2.0
pkgrel=1
pkgdesc="Local-first desktop proofreader with linters, local LLM and analytics"
arch=('x86_64' 'aarch64')
license=('MIT')
depends=('gtk3' 'webkit2gtk-4.1' 'librsvg')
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
  install -Dm755 "src-tauri/target/release/local-proofread" \
    "$pkgdir/usr/bin/local-proofread"
  install -Dm644 "packaging/local-proofread.desktop" \
    "$pkgdir/usr/share/applications/local-proofread.desktop"
  install -Dm644 "src-tauri/icons/32x32.png" \
    "$pkgdir/usr/share/icons/hicolor/32x32/apps/local-proofread.png"
  install -Dm644 "src-tauri/icons/128x128.png" \
    "$pkgdir/usr/share/icons/hicolor/128x128/apps/local-proofread.png"
  install -Dm644 "src-tauri/icons/128x128@2x.png" \
    "$pkgdir/usr/share/icons/hicolor/256x256/apps/local-proofread.png"
  install -Dm644 "src-tauri/icons/icon.png" \
    "$pkgdir/usr/share/icons/hicolor/512x512/apps/local-proofread.png"
}
