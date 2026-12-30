<p align="center">
  <img src="assets/icon/dev.animoe.png" alt="AniMoe logo" width="160">
</p>

<h1 align="center">AniMoe</h1>

<p align="center">A native desktop client for <a href="https://anilist.co">AniList</a>, built in Rust with GPUI.</p>

> **Work in progress.** AniMoe is under active development. Features are incomplete or changing, and there are no stability guarantees yet — expect rough edges and breaking changes.

## Requirements

- The Rust toolchain pinned by `rust-toolchain.toml` (installed automatically by `rustup`).
- A desktop session supported by GPUI (Wayland or X11 on Linux; macOS and Windows are not verified yet).
- Build tools for native dependencies (`cc`, `pkg-config`, and the usual Wayland/X11 development packages on Linux).

## Getting started

AniMoe signs in through AniList's OAuth API. It needs your own AniList API application credentials at build time.

1. Create an AniList API application at <https://anilist.co/settings/developer> and register the redirect URI you intend to use (the default loopback relay is `http://localhost:2013/callback`).
2. Copy the credential template and fill in your values:

   ```sh
   cp crates/app/src/credential.example.rs crates/app/src/credential.rs
   # edit crates/app/src/credential.rs: CLIENT_ID, CLIENT_SECRET, REDIRECT_URI
   ```

   `crates/app/src/credential.rs` is gitignored and must not be committed. `crates/app/build.rs` stops the build with an explanatory error if the file is missing or still holds placeholder values.

3. Build and run:

   ```sh
   cargo run -p app
   ```

   The debug binary is `target/debug/animoe`; for a release build run `cargo build --release -p app`.

## Repository layout

| Crate | Responsibility |
| --- | --- |
| `crates/app` | Application entry point, window bootstrap, logging, tray, HTTP client and credential wiring |
| `crates/views` | Shell, chrome, screens and shared UI compositions |
| `crates/state` | Reactive application state and asynchronous orchestration |
| `crates/anilist` | AniList GraphQL client, queries, domain models and OAuth flow (GPUI-free) |
| `crates/storage` | SQLite persistence and caching (GPUI-free) |
| `crates/ui` | Design system: theme tokens, motion, controls and layout primitives |
| `crates/router` | Navigation destinations and history |
| `crates/input` | Keyboard shortcuts and input scopes |
| `crates/icons` | Embedded icon registry and SVG assets |
| `crates/embed` | Build-time asset embedding helper |

Design and architecture notes live in [`docs/`](docs/).

## Development checks

```sh
cargo fmt --all -- --check
cargo check --workspace --all-features --all-targets
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
```

## License

AniMoe is free software: you can redistribute it and/or modify it under the terms of the **GNU General Public License, version 3.0 or later** (GPL-3.0-or-later). See [`LICENSE`](LICENSE) for the full license text.

This program is distributed in the hope that it will be useful, but **without any warranty**; without even the implied warranty of merchantability or fitness for a particular purpose.

## Special thanks

Special thanks to [Sonora](https://github.com/sonorahq/sonora) and its contributors, which served as the architectural and visual reference for AniMoe.
