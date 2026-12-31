# AniMoe Android wrapper

Everything Android-specific lives in this directory. The UI, state and
business logic stay in the shared `app` crate; `android_main` only creates the
`gpui-mobile` platform application and calls `app::run`.

The crates in `vendor/gpui-mobile` are pinned to upstream
`itsbalamurali/gpui-mobile` commit
`247d46235e3f5b09db8ef69c216d5ce3b354ce4e`, with a local compatibility patch
for the workspace's `sonorahq/gpui` revision
`2fb8c01ae0ab4b361ccb38728fe56141eb2a66ea`. `PATCHED_FROM` records the base
commit.

## Build

Prerequisites: Android SDK with platform 35 and build-tools 35, NDK 28.2,
JDK 17, Rust target `aarch64-linux-android`, `cargo-ndk`.

```sh
rustup target add aarch64-linux-android
export ANDROID_HOME=/path/to/android-sdk
export ANDROID_NDK_HOME=$ANDROID_HOME/ndk/28.2.13676358
export JAVA_HOME=/path/to/jdk-17
cd crates/app/android
./build.sh debug      # or: ./build.sh release
```

Or run the two steps directly:

```sh
cd crates/app/android
cargo ndk -t arm64-v8a -P 29 -o gradle/app/src/main/jniLibs build
cd gradle && ./gradlew assembleDebug
```

The debug APK lands in
`crates/app/android/gradle/app/build/outputs/apk/debug/app-debug.apk`; the
release APK uses `assembleRelease`.

Install with:

```sh
adb install -r crates/app/android/gradle/app/build/outputs/apk/debug/app-debug.apk
adb logcat -s animoe
```

## Sign-in and networking

HTTPS uses `rustls-platform-verifier` through `reqwest`. The wrapper calls
`rustls_platform_verifier::android::init_with_env` from `android_main` before
the shared app builds any HTTP client, and the matching JVM component is
vendored as `gradle/app/libs/rustls-platform-verifier-0.2.0.aar` (from the
upstream `maven-archive` branch, matching `rustls-platform-verifier-android`
0.2.0 in `Cargo.lock`). That AAR is compiled from Kotlin and does not declare
the stdlib, so Gradle adds `kotlin-stdlib` explicitly.

Android has no persisted keyring backend (the `keyring` crate's fallback is an
in-process mock), so the shared token vault is pinned to the app-private
`token.bin` file store on Android.

Running `cargo build` from the repository root builds only the desktop app:
the Android workspace is excluded from the root workspace.
