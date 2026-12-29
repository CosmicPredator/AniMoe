
# Project Instructions — AniMoe

## Project Vision

Build a high-quality native desktop application for AniList using Rust and GPUI.

Sonora (https://github.com/sonorahq/sonora) is the primary architectural and UI/UX reference.

The application must follow Sonora's engineering philosophy:
- Native rendering with GPUI.
- Modular Rust workspace.
- Reusable, composable UI components.
- Centralized design tokens and theming.
- Declarative view composition.
- Reactive application state.
- Explicit navigation and routing.
- Well-separated domain logic.
- Smooth, purposeful animations.
- Consistent keyboard interactions.
- Asynchronous operations without blocking the UI.

This is an AniList client, not a music player.

## Technology Stack

Use:
- Rust (2024 edition, where compatible).
- GPUI using the same upstream/fork and revision strategy as Sonora.
- Tokio for asynchronous operations where appropriate.
- AniList GraphQL API.
- SQLite for persistent application data and caching.
- Serde for serialization.
- Reqwest for HTTP communication.
- Tracing for structured logging.
- Fluent for localization.

Do not introduce another UI framework.

Do not introduce React, Electron, Tauri, WebView-based application shells, or a web frontend.

Prefer existing Sonora-compatible dependencies and patterns over introducing alternatives.

## Architecture

Use a Cargo workspace.

Separate responsibilities into logical crates:

- app: Application entry point and window initialization.
- views: Screens, layouts and application chrome.
- state: Application state and asynchronous orchestration.
- anilist: GraphQL client, API operations, models and domain abstractions.
- storage: SQLite persistence and caching.
- ui: Reusable components and design system.
- router: Navigation destinations and navigation history.
- input: Keyboard shortcuts and input handling.
- icons: Icon registry and asset management.
- i18n: Localization.

Maintain strict dependency direction.

UI components must not depend on AniList API implementations.

Views must not implement GraphQL operations directly.

The API layer must not depend on GPUI.

Keep domain models independent of presentation.

## UI/UX Requirements

Study Sonora before implementing components.

Reproduce its design philosophy:
- Consistent spacing.
- Typography hierarchy.
- Reusable controls.
- Theme-driven colors.
- Consistent corner radii.
- Responsive layouts.
- Subtle transparency and layering where appropriate.
- Smooth transitions.
- Hover, focus, pressed and disabled states.
- Loading placeholders.
- Empty states.
- Error states.

Do not hardcode colors, dimensions or animation timings in individual screens.

Use centralized design tokens.

Do not create duplicate components when an existing component can be extended.

## Animation Requirements

Animations must feel native and intentional.

Study how Sonora handles:
- View transitions.
- Hover animations.
- Sidebar expansion and collapse.
- Modal presentation.
- Content appearance.
- Interactive controls.
- Scroll-related behavior.

Use GPUI's native animation capabilities.

Avoid excessive animations and unnecessary GPU work.

Animations must remain consistent throughout the application.

## Code Quality

- Keep functions small and focused.
- Avoid unnecessary abstractions.
- Prefer explicit types.
- Handle errors properly.
- Avoid unwrap() in production paths.
- Document non-obvious behavior.
- Do not duplicate business logic.
- Do not introduce unnecessary dependencies.
- Keep GPUI rendering code separate from domain operations.

## Development Rules

Never implement the entire application in one pass.

Work in explicit, reviewable phases.

Before each phase:
1. Inspect the existing implementation.
2. Identify affected modules.
3. Explain the proposed changes.
4. Identify dependencies and risks.

After each phase:
1. Run cargo fmt.
2. Run cargo check.
3. Run relevant tests.
4. Run clippy where practical.
5. Fix regressions before proceeding.
6. Update project documentation.

Do not silently skip failed tests.

Do not replace existing implementations without understanding them.

Do not claim functionality is complete unless it has been implemented and verified.

## Reference Integrity

Sonora is an architectural and visual reference.

Do not blindly copy music-player-specific concepts.

Translate the underlying patterns into AniList equivalents.

For example:
- Music library → Anime and manga library.
- Artist/album pages → Anime/manga details.
- Playback queue → Watch/read progress and planning.
- Music search → AniList search.
- Playlists → Custom collections.
- Playback controls → Episode and chapter progress controls.

Maintain an independent product identity.
