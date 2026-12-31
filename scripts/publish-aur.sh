#!/usr/bin/env bash
# Publishes the animoe-bin AUR package for a tagged release.
#
# Environment:
#   RELEASE_TAG    git tag of the release (e.g. v0.1.0)
#   VERSION        version in the asset names (tag without the leading v)
#   PKGVER         Arch-safe pkgver (dots instead of hyphens)
#   ASSET_DIR      directory holding the downloaded Linux tarballs
#   AUR_SSH_KEY    private SSH key with push access to aur.archlinux.org
set -euo pipefail

RELEASE_TAG="${RELEASE_TAG:?RELEASE_TAG is required}"
VERSION="${VERSION:?VERSION is required}"
PKGVER="${PKGVER:?PKGVER is required}"
ASSET_DIR="${ASSET_DIR:-dist}"
AUR_SSH_KEY="${AUR_SSH_KEY:?AUR_SSH_KEY is required}"

x64_tar="${ASSET_DIR}/AniMoe-${VERSION}-linux-x64.tar.gz"
arm_tar="${ASSET_DIR}/AniMoe-${VERSION}-linux-arm64.tar.gz"
[[ -f "$x64_tar" && -f "$arm_tar" ]] || { echo "missing Linux tarballs in $ASSET_DIR" >&2; exit 1; }
sha_x64="$(sha256sum "$x64_tar" | awk '{print $1}')"
sha_arm="$(sha256sum "$arm_tar" | awk '{print $1}')"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
pkgdir="$work/animoe-bin"
mkdir -p "$pkgdir"

# Render PKGBUILD.
sed -e "s|__PKGVER__|$PKGVER|g" \
    -e "s|__TAG__|$RELEASE_TAG|g" \
    -e "s|__VERSION__|$VERSION|g" \
    -e "s|__SHA_X64__|$sha_x64|g" \
    -e "s|__SHA_ARM64__|$sha_arm|g" \
    packaging/aur/PKGBUILD.in >"$pkgdir/PKGBUILD"

# Render .SRCINFO directly (AUR rejects a missing or stale one).
cat >"$pkgdir/.SRCINFO" <<EOF
pkgbase = animoe-bin
	pkgdesc = Native desktop client for AniList
	pkgver = ${PKGVER}
	pkgrel = 1
	url = https://github.com/CosmicPredator/AniMoe
	arch = x86_64
	arch = aarch64
	license = GPL-3.0-or-later
	provides = animoe
	conflicts = animoe
	depends = fontconfig
	depends = freetype2
	depends = libxkbcommon
	depends = libxkbcommon-x11
	depends = libx11
	depends = libxcb
	depends = libxcursor
	depends = libxi
	depends = libxrandr
	depends = libglvnd
	depends = wayland
	depends = hicolor-icon-theme
	depends = desktop-file-utils
	options = !strip
	source_x86_64 = animoe-bin-${PKGVER}-x86_64.tar.gz::https://github.com/CosmicPredator/AniMoe/releases/download/${RELEASE_TAG}/AniMoe-${VERSION}-linux-x64.tar.gz
	source_aarch64 = animoe-bin-${PKGVER}-aarch64.tar.gz::https://github.com/CosmicPredator/AniMoe/releases/download/${RELEASE_TAG}/AniMoe-${VERSION}-linux-arm64.tar.gz
	sha256sums_x86_64 = ${sha_x64}
	sha256sums_aarch64 = ${sha_arm}

pkgname = animoe-bin
EOF

# Install the AUR key and trust aur.archlinux.org.
mkdir -p "$HOME/.ssh"
chmod 700 "$HOME/.ssh"
if [[ "$AUR_SSH_KEY" == *"PRIVATE KEY"* ]]; then
    printf '%s\n' "$AUR_SSH_KEY" >"$HOME/.ssh/aur"
else
    printf '%s' "$AUR_SSH_KEY" | base64 -d >"$HOME/.ssh/aur"
    printf '\n' >>"$HOME/.ssh/aur"
fi
chmod 600 "$HOME/.ssh/aur"
ssh-keyscan -t ed25519,rsa aur.archlinux.org >>"$HOME/.ssh/known_hosts" 2>/dev/null || true
export GIT_SSH_COMMAND="ssh -i $HOME/.ssh/aur -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes"

AUR_URL="ssh://aur@aur.archlinux.org/animoe-bin.git"
# AUR creates a package repository on the first push to its URL. Cloning a
# missing package yields an empty repository; if that fails for any reason we
# initialize the same repository locally and let the first push create it.
if git -c init.defaultBranch=master clone "$AUR_URL" "$work/repo" 2>"$work/clone.log"; then
    if git -C "$work/repo" rev-parse --verify --quiet HEAD >/dev/null 2>&1; then
        echo "publish-aur: updating the existing animoe-bin repository"
        git -C "$work/repo" checkout master
    else
        echo "publish-aur: animoe-bin does not exist on AUR yet; the first push will create it"
        git -C "$work/repo" symbolic-ref HEAD refs/heads/master
    fi
else
    echo "publish-aur: cloning AUR failed; initializing animoe-bin to create it on push" >&2
    sed 's/^/  /' "$work/clone.log" >&2 || true
    mkdir -p "$work/repo"
    git -C "$work/repo" -c init.defaultBranch=master init
    git -C "$work/repo" remote add origin "$AUR_URL"
    git -C "$work/repo" symbolic-ref HEAD refs/heads/master
fi
cp "$pkgdir/PKGBUILD" "$pkgdir/.SRCINFO" "$work/repo/"
git -C "$work/repo" config user.name "Cosmic Predator"
git -C "$work/repo" config user.email "cosmicpredator@proton.me"
git -C "$work/repo" add PKGBUILD .SRCINFO
if git -C "$work/repo" diff --cached --quiet; then
    echo "animoe-bin is already up to date"
else
    git -C "$work/repo" commit -m "Update to ${VERSION}"
    git -C "$work/repo" push origin master
fi
