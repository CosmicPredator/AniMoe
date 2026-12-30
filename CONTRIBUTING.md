# Contributing to AniMoe

Thanks for considering contributing to AniMoe! This document describes how to set up the project, the expectations for changes, and how to submit them.

## Getting started

AniMoe is a native desktop AniList client written in Rust with GPUI.

1. Install the Rust toolchain pinned by `rust-toolchain.toml` (rustup does this automatically when you enter the repository).
2. Install the native build dependencies for your platform (on Linux: `cc`, `pkg-config`, and the Wayland/X11 development packages).
3. Set up AniList API credentials for local builds:

   ```sh
   cp crates/app/src/credential.example.rs crates/app/src/credential.rs
   # fill in CLIENT_ID, CLIENT_SECRET and REDIRECT_URI
   ```

   `crates/app/src/credential.rs` is gitignored. **Never commit it or paste its contents into an issue, PR, screenshot, or log.** The build script rejects missing or placeholder credentials with a helpful error.
4. Run the app:

   ```sh
   cargo run -p app
   ```

See [`README.md`](README.md) for more details and the repository layout.

## Development checks

Before opening a pull request, make sure these pass from the repository root:

```sh
cargo fmt --all -- --check
cargo check --workspace --all-features --all-targets
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
```

CI runs the same validation on pull requests and pushes to `main`.

## Project guidelines

- Keep changes focused and reviewable. Open an issue or discussion first for large features or architectural changes.
- Follow the existing crate boundaries:
  - `ui` contains reusable, domain-agnostic design-system components.
  - `views` contains screens and compositions and must not call the AniList API directly.
  - `state` owns reactive application state and asynchronous orchestration.
  - `anilist` owns the GraphQL client, API operations, models and OAuth flow and must stay GPUI-free.
  - `storage` owns SQLite persistence and caching and must stay GPUI-free.
- Use design tokens for colors, spacing, radii, type sizes and animation timings. Do not hardcode values in screens; extend an existing component before adding a duplicate one.
- User-facing copy is plain English literals for now.
- Follow GPUI native patterns for rendering and animation.
- Avoid `unwrap()` in production paths where an error can be handled.
- Update documentation (`README.md`, `docs/`, `CHANGELOG.md`) when a change warrants it.
- AniMoe is licensed under **GPL-3.0-or-later**. By contributing, you agree your contributions are licensed under the same terms.

## Submitting changes

1. Fork the repository and create a branch from `main`.
2. Make your change with clear commit messages.
3. Run the development checks above.
4. Open a pull request using the repository's PR template. Describe what changed, why, how it was verified, and note anything you could not test locally (especially platform-specific behavior).
5. Keep credentials, tokens, personal data and local database files out of commits and attachments.

Bug reports and feature requests use the issue templates under `.github/ISSUE_TEMPLATE/`. For security issues, do not open a public issue; report them privately through GitHub.

## AI assistance disclosure

AniMoe is developed with the assistance of AI coding tools. Contributors may use AI assistance, provided that:

- A human contributor reviews, understands and takes responsibility for every submitted change.
- All development checks and manual verification still apply; AI-assisted code is held to the same standards as any other contribution.
- Substantial AI assistance is disclosed in the pull request description so reviewers know to give the change extra scrutiny.
- Credentials, secrets, private user data and copyrighted material are never provided to AI tools or included in generated output.

AI tools are helpers, not maintainers: the project's human maintainers make the final decisions on what is merged and released.
