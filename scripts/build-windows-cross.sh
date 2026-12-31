#!/usr/bin/env bash
# Cross-compiles AniMoe's Windows targets from Linux or macOS.
#
# Usage: scripts/build-windows-cross.sh [cargo xwin args...]
# With no arguments it runs a release build for x86_64 Windows.
#
# GPUI's Windows release build normally compiles HLSL with fxc.exe, which only
# runs on Windows; point it at the precompiled D3D11 shaders bundled in the
# repository instead.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export GPUI_SHADERS_DIR="$root/assets/shaders/gpui-d3d11"

if [[ $# -eq 0 ]]; then
    set -- build --release -p app --target x86_64-pc-windows-msvc
fi
exec cargo xwin "$@"
