#!/usr/bin/env bash
# Packages the built Linux binary into a tarball, .deb, .rpm and AppImage.
#
# Environment:
#   VERSION        release version (archive names / AppImage)
#   ARCH           x64 or arm64
#   DEB_VERSION    version for the Debian package (defaults to VERSION)
#   RPM_VERSION    version for the RPM package (defaults to VERSION)
#   BINARY         path to the built executable (default target/release/animoe)
#   DIST           output directory (default dist)
#   SKIP_APPIMAGE  set to 1 to skip the AppImage (debugging)
set -euo pipefail

VERSION="${VERSION:?VERSION is required}"
ARCH="${ARCH:?ARCH (x64|arm64) is required}"
DEB_VERSION="${DEB_VERSION:-$VERSION}"
RPM_VERSION="${RPM_VERSION:-$VERSION}"
BINARY="${BINARY:-target/release/animoe}"
DIST="${DIST:-dist}"
ROOT="$(pwd)"

mkdir -p "$DIST"

case "$ARCH" in
    x64)   NFPM_ARCH=amd64; APPIMAGE_ARCH=x86_64 ;;
    arm64) NFPM_ARCH=arm64; APPIMAGE_ARCH=aarch64 ;;
    *) echo "unsupported ARCH: $ARCH" >&2; exit 1 ;;
esac

# 1. Flat tarball (binary + desktop + icon + docs), used by the AUR package too.
stage="$(mktemp -d)"
cp "$BINARY" "$stage/animoe"
cp packaging/linux/dev.animoe.desktop "$stage/dev.animoe.desktop"
cp assets/icon/dev.animoe-512.png "$stage/dev.animoe.png"
cp LICENSE README.md "$stage/"
tar -czf "$DIST/AniMoe-${VERSION}-linux-${ARCH}.tar.gz" -C "$stage" \
    animoe dev.animoe.desktop dev.animoe.png LICENSE README.md
rm -rf "$stage"

# 2. .deb and .rpm via nfpm (needs `nfpm` on PATH).
if ! command -v nfpm >/dev/null 2>&1; then
    echo "nfpm is required (go install github.com/goreleaser/nfpm/v2/cmd/nfpm@latest)" >&2
    exit 1
fi
render_nfpm() {
    local version="$1" out="$2"
    sed -e "s|__ROOT__|$ROOT|g" \
        -e "s|__BINARY__|$BINARY|g" \
        -e "s|__ARCH__|$NFPM_ARCH|g" \
        -e "s|__VERSION__|$version|g" \
        packaging/linux/nfpm.yaml >"$out"
}
cfg="$(mktemp --suffix=.yaml)"
render_nfpm "$DEB_VERSION" "$cfg"
nfpm package --config "$cfg" --packager deb --target "$DIST/AniMoe-${VERSION}-linux-${ARCH}.deb"
render_nfpm "$RPM_VERSION" "$cfg"
nfpm package --config "$cfg" --packager rpm --target "$DIST/AniMoe-${VERSION}-linux-${ARCH}.rpm"
rm -f "$cfg"

# 3. AppImage: linuxdeploy bundles the runtime libraries into an AppDir.
if [[ "${SKIP_APPIMAGE:-0}" != "1" ]]; then
    tools="$(mktemp -d)"
    appdir="$tools/AppDir"
    mkdir -p "$appdir/usr/bin" "$appdir/usr/share/applications" \
        "$appdir/usr/share/icons/hicolor/512x512/apps"
    cp "$BINARY" "$appdir/usr/bin/animoe"
    cp packaging/linux/dev.animoe.desktop "$appdir/usr/share/applications/dev.animoe.desktop"
    cp assets/icon/dev.animoe-512.png "$appdir/usr/share/icons/hicolor/512x512/apps/dev.animoe.png"

    curl -fsSL -o "$tools/linuxdeploy.AppImage" \
        "https://github.com/linuxdeploy/linuxdeploy/releases/download/continuous/linuxdeploy-${APPIMAGE_ARCH}.AppImage"
    chmod +x "$tools/linuxdeploy.AppImage"
    (
        cd "$tools"
        export APPIMAGE_EXTRACT_AND_RUN=1
        export NO_STRIP=1
        export ARCH="$APPIMAGE_ARCH"
        ./linuxdeploy.AppImage --appdir "$appdir" \
            --executable "$appdir/usr/bin/animoe" \
            --desktop-file "$appdir/usr/share/applications/dev.animoe.desktop" \
            --icon-file "$appdir/usr/share/icons/hicolor/512x512/apps/dev.animoe.png" \
            --output appimage --no-appstream
    )
    built="$(find "$tools" -maxdepth 1 -name '*.AppImage' ! -name linuxdeploy.AppImage | head -n1)"
    if [[ -z "$built" ]]; then
        echo "linuxdeploy did not produce an AppImage" >&2
        exit 1
    fi
    mv "$built" "$DIST/AniMoe-${VERSION}-linux-${ARCH}.AppImage"
    rm -rf "$tools"
fi

ls -lh "$DIST"/AniMoe-"${VERSION}"-linux-"${ARCH}"*
