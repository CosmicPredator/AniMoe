#!/usr/bin/env bash
# Writes crates/app/src/credential.rs from the environment.
#
# Release builds must provide ANILIST_CLIENT_ID, ANILIST_CLIENT_SECRET and
# ANILIST_CALLBACK_URL (repository secrets). PR validation from forks has no
# secrets, so `ALLOW_CI_FALLBACK=1` fills non-placeholder dummy values there.
set -euo pipefail

client_id="${ANILIST_CLIENT_ID:-}"
client_secret="${ANILIST_CLIENT_SECRET:-}"
redirect_uri="${ANILIST_CALLBACK_URL:-}"

if [[ -z "$client_id" || -z "$client_secret" || -z "$redirect_uri" ]]; then
    if [[ "${ALLOW_CI_FALLBACK:-0}" == "1" ]]; then
        echo "write-credentials: secrets unavailable; using compile-only CI placeholders" >&2
        client_id="${client_id:-ci-client-id}"
        client_secret="${client_secret:-ci-client-secret}"
        redirect_uri="${redirect_uri:-http://localhost:2013/callback}"
    else
        echo "write-credentials: missing ANILIST_CLIENT_ID / ANILIST_CLIENT_SECRET / ANILIST_CALLBACK_URL" >&2
        exit 1
    fi
fi

rust_escape() {
    printf '%s' "$1" | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g'
}

cat >crates/app/src/credential.rs <<EOF
//! Generated CI credential file — never commit this file.

pub const CLIENT_ID: &str = "$(rust_escape "$client_id")";
pub const CLIENT_SECRET: &str = "$(rust_escape "$client_secret")";
pub const REDIRECT_URI: &str = "$(rust_escape "$redirect_uri")";
EOF
