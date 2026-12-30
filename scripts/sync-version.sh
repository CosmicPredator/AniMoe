#!/usr/bin/env bash
# Sets the workspace package version (used by every crate and the About pane)
# to the release version before a release build. CI checkouts are throwaway, so
# this change is never committed.
set -euo pipefail

VERSION="${1:?VERSION is required}"
python3 - "$VERSION" <<'PY'
import re
import sys

version = sys.argv[1]
if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+(?:[-+][0-9A-Za-z.-]+)?", version):
    raise SystemExit(f"sync-version: '{version}' is not a valid Cargo semver")

path = "Cargo.toml"
lines = open(path, encoding="utf-8").read().splitlines(keepends=True)
in_package = False
changed = False
for index, line in enumerate(lines):
    stripped = line.strip()
    if stripped == "[workspace.package]":
        in_package = True
        continue
    if in_package and stripped.startswith("["):
        break
    if in_package and re.match(r"^version\s*=", stripped):
        lines[index] = f'version = "{version}"\n'
        changed = True
        break
if not changed:
    raise SystemExit("sync-version: [workspace.package] version not found")
open(path, "w", encoding="utf-8").writelines(lines)
PY
