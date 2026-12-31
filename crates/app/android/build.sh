#!/usr/bin/env bash
# Builds the AniMoe Android native library and debug APK.
#
# Requirements:
#   - Rust target aarch64-linux-android
#   - cargo-ndk
#   - Android SDK + NDK (ANDROID_HOME / ANDROID_NDK_HOME)
#   - JDK 17 (JAVA_HOME)
#
# Usage: ./build.sh [debug|release]
set -euo pipefail

PROFILE="${1:-debug}"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
JNI_LIBS="$HERE/gradle/app/src/main/jniLibs"

if [[ -z "${ANDROID_HOME:-}" ]]; then
    echo "ANDROID_HOME must point to the Android SDK" >&2
    exit 1
fi
if [[ -z "${ANDROID_NDK_HOME:-}" ]]; then
    echo "ANDROID_NDK_HOME must point to the Android NDK" >&2
    exit 1
fi

export PATH="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin:$PATH"

cd "$HERE"
if [[ "$PROFILE" == "release" ]]; then
    cargo ndk -t arm64-v8a -P 29 -o "$JNI_LIBS" build --release
    cd "$HERE/gradle"
    ./gradlew assembleRelease
else
    cargo ndk -t arm64-v8a -P 29 -o "$JNI_LIBS" build
    cd "$HERE/gradle"
    ./gradlew assembleDebug
fi
