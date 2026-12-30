#!/usr/bin/env bash
# Extracts the CHANGELOG section for a version into a release-notes file.
# Falls back to the whole CHANGELOG when no matching heading exists.
#
# Usage: changelog-release.sh <version> <output>
set -euo pipefail

VERSION="${1:?VERSION is required}"
OUTPUT="${2:?OUTPUT is required}"

python3 - "$VERSION" "$OUTPUT" <<'PY'
import re
import sys

version, output = sys.argv[1], sys.argv[2]
text = open("CHANGELOG.md", encoding="utf-8").read()
candidates = [version]
if "-" in version:
    candidates.append(version.split("-", 1)[0])
candidates.append("Unreleased")

lines = text.splitlines(keepends=True)
for candidate in candidates:
    heading = re.compile(rf"^##\s+\[?{re.escape(candidate)}\]?", re.IGNORECASE)
    start = None
    for index, line in enumerate(lines):
        if heading.match(line):
            start = index
            break
    if start is None:
        continue
    end = len(lines)
    for index in range(start + 1, len(lines)):
        if re.match(r"^##\s+\[", lines[index]):
            end = index
            break
    section = "".join(lines[start:end]).strip()
    if section:
        open(output, "w", encoding="utf-8").write(section + "\n")
        print(f"changelog-release: wrote section for {candidate}")
        raise SystemExit(0)

open(output, "w", encoding="utf-8").write(text)
print("changelog-release: no matching section; using the full CHANGELOG")
PY
