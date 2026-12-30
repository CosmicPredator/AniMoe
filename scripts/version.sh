#!/usr/bin/env bash
# Resolves the release version from the git ref.
#
# Tagged builds (`refs/tags/<tag>`) use the tag verbatim. Every other build
# ("dirty" releases from a branch or workflow_dispatch) uses the latest tag
# plus the short commit hash: `<tag>-<sha>`.
#
# Prints `KEY=value` lines; when GITHUB_OUTPUT is set, appends them there too.
set -euo pipefail

if [[ "${GITHUB_REF_TYPE:-}" == "tag" && -n "${GITHUB_REF_NAME:-}" ]]; then
    release_tag="$GITHUB_REF_NAME"
    is_tag=true
else
    base="$(git describe --tags --abbrev=0 2>/dev/null || true)"
    if [[ -z "$base" ]]; then
        base="v0.1.0"
    fi
    sha="$(git rev-parse --short=7 HEAD)"
    release_tag="${base}-${sha}"
    is_tag=false
fi

version="${release_tag#v}"
# Debian: an untagged tag suffix (or prerelease) becomes the revision ~suffix
# so it sorts before the final release; rpm keeps a tilde-safe version.
if [[ "$version" == *-* ]]; then
    pre="${version#*-}"
    deb_version="${version%%-*}~${pre}"
    rpm_version="${version%%-*}~${pre}"
    aur_pkgver="${version//-/.}"
    prerelease=true
else
    deb_version="$version"
    rpm_version="$version"
    aur_pkgver="$version"
    if [[ "$is_tag" == "true" ]]; then
        prerelease=false
    else
        prerelease=true
    fi
fi

emit() {
    printf '%s=%s\n' "$1" "$2"
    if [[ -n "${GITHUB_OUTPUT:-}" ]]; then
        printf '%s=%s\n' "$1" "$2" >>"$GITHUB_OUTPUT"
    fi
}

emit release_tag "$release_tag"
emit version "$version"
emit deb_version "$deb_version"
emit rpm_version "$rpm_version"
emit aur_pkgver "$aur_pkgver"
emit is_tag "$is_tag"
emit prerelease "$prerelease"
