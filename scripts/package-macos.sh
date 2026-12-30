#!/usr/bin/env bash
# Bundles the built macOS binary into AniMoe.app, signs/notarizes it when the
# signing environment is present, and archives it as a .tar.gz and a .dmg.
#
# Environment: VERSION, ARCH (x64|arm64), BINARY (default target/release/animoe),
# DIST (default dist).
# Optional signing/notarization:
#   SIGN_IDENTITY         Developer ID Application identity (from the keychain)
#   APPLE_ID, APPLE_TEAM_ID, APPLE_APP_PASSWORD  (notarization credentials)
set -euo pipefail

VERSION="${VERSION:?VERSION is required}"
ARCH="${ARCH:?ARCH is required}"
BINARY="${BINARY:-target/release/animoe}"
DIST="${DIST:-dist}"

mkdir -p "$DIST"
appdir="$DIST/AniMoe.app"
rm -rf "$appdir"
mkdir -p "$appdir/Contents/MacOS" "$appdir/Contents/Resources"

cp "$BINARY" "$appdir/Contents/MacOS/animoe"
chmod 755 "$appdir/Contents/MacOS/animoe"
cp LICENSE "$appdir/Contents/Resources/LICENSE"

# Info.plist with the release version.
sed "s|__VERSION__|$VERSION|g" packaging/macos/Info.plist >"$appdir/Contents/Info.plist"

# Build AniMoe.icns from the 1024 px source icon.
iconset="$(mktemp -d)/AniMoe.iconset"
mkdir -p "$iconset"
src="assets/icon/dev.animoe.png"
for spec in "16 16x16" "32 16x16@2x" "32 32x32" "64 32x32@2x" \
            "128 128x128" "256 128x128@2x" "256 256x256" "512 256x256@2x" \
            "512 512x512" "1024 512x512@2x"; do
    set -- $spec
    size="$1"
    name="$2"
    sips -z "$size" "$size" "$src" --out "$iconset/icon_${name}.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$appdir/Contents/Resources/AniMoe.icns"

# Sign with the Developer ID identity when configured; otherwise ad-hoc sign
# so Apple Silicon does not reject the bundle outright.
if [[ -n "${SIGN_IDENTITY:-}" ]]; then
    codesign --force --deep --options runtime --timestamp --sign "$SIGN_IDENTITY" "$appdir"
else
    codesign --force --deep --sign - "$appdir" >/dev/null 2>&1 || true
fi

# Notarize and staple the app itself when Apple credentials are configured.
if [[ -n "${APPLE_ID:-}" && -n "${APPLE_TEAM_ID:-}" && -n "${APPLE_APP_PASSWORD:-}" ]]; then
    zipfile="$(mktemp -d)/AniMoe.zip"
    ditto -c -k --keepParent "$appdir" "$zipfile"
    xcrun notarytool submit "$zipfile" \
        --apple-id "$APPLE_ID" \
        --team-id "$APPLE_TEAM_ID" \
        --password "$APPLE_APP_PASSWORD" \
        --wait
    xcrun stapler staple "$appdir"
    rm -rf "$(dirname "$zipfile")"
fi

tar -czf "$DIST/AniMoe-${VERSION}-macos-${ARCH}.tar.gz" -C "$DIST" AniMoe.app

# DMG: the app beside an Applications shortcut.
dmgstage="$(mktemp -d)"
cp -R "$appdir" "$dmgstage/AniMoe.app"
ln -s /Applications "$dmgstage/Applications"
dmg="$DIST/AniMoe-${VERSION}-macos-${ARCH}.dmg"
rm -f "$dmg"
hdiutil create -volname "AniMoe" -srcfolder "$dmgstage" -ov -format UDZO "$dmg" >/dev/null
if [[ -n "${SIGN_IDENTITY:-}" ]]; then
    codesign --force --sign "$SIGN_IDENTITY" --timestamp "$dmg"
fi
if [[ -n "${APPLE_ID:-}" && -n "${APPLE_TEAM_ID:-}" && -n "${APPLE_APP_PASSWORD:-}" ]]; then
    xcrun notarytool submit "$dmg" \
        --apple-id "$APPLE_ID" \
        --team-id "$APPLE_TEAM_ID" \
        --password "$APPLE_APP_PASSWORD" \
        --wait
    xcrun stapler staple "$dmg"
fi
rm -rf "$dmgstage" "$appdir"

ls -lh "$DIST/AniMoe-${VERSION}-macos-${ARCH}".{tar.gz,dmg}
