# Changelog

All notable changes to AniMoe are documented here.

## [0.1.1] - 2027-01-01

Happy New Year! 🎉 Wishing you a bright, healthy and anime-filled year ahead — thank you for using AniMoe.

### Added

- Playback tracking from the foreground window title: detects players and browsers on Windows, Linux X11 and wlroots-style Wayland, with time-based progress saving. Replaces the mpv socket and VLC HTTP polling.
- MSIX bundle packaging for Microsoft Store submission (x64 and arm64).
- Next-airing agenda popup in the title bar clock, grouped by day with covers, countdowns and clock times.
- Two-column Home dashboard: Your activity on the left, Quick update, Trending now and Recently updated in a second independently scrolling column on the right.
- App scale setting (50–200%) in Appearance, persisted across restarts.
- Richer notifications: actor heading, action line, quoted context preview and relative time; desktop popups include the context too.
- Richer activity rows: list metadata (format, length, score), message recipients, pinned marker and full markdown text.
- Experimental Android app wrapper under `crates/app/android`.

### Changed

- Redesigned Quick update hover popover with a rounded progress capsule and circular stepper controls.
- Enlarged notifications and activity panels with more visible content and denser detail.
- Improved touch/compact window controls and layout behaviour.
- Updated Home activity list spacing and typography for readability.

### Fixed

- Progress capsule fill now stays inside its rounded pill.
- Wide-screen media, character and review pages now fill the page content width.
- Corrected Linux AppImage packaging flags and macOS shader environment.
- Improved network error messages by preserving the full error chain.

## [0.1.0] - 2026-12-30

### Added

- Native desktop client for AniList built with Rust and GPUI.
- OAuth browser sign-in with credentials compiled from a local gitignored `credential.rs`.
- Home dashboard with activity feed, quick progress update cards, next airing timeline, trending shelf, recent updates and infinite-scroll activity paging.
- Anime and manga libraries with grid/table views, search (romaji, native, english and synonyms), offline filters, entry editor, reload and custom lists.
- Media details with banner hero, overview markdown, characters, staff, activity, reviews, statistics and relations tabs; add-to-list / edit-entry modal.
- Explore page with Anime, Manga, Characters, Staff and Users categories, birthday-today filter, in-page search and advanced AniList filters.
- Global search popup with animated frosted-glass presentation for media, characters, staff and users.
- Character and staff pages with appearances, credits, voice actors and profile facts.
- User profiles with statistics charts, favourites, activity and About popup.
- Settings for appearance (themes, corners, rows, tint, fonts, text size, motion, persisted across restarts), accounts, tray/close-to-tray, start page, tracking (mpv and VLC), storage and about.
- Cross-platform system tray icon (Linux StatusNotifierItem, Windows tray icon, macOS menu bar) with close-to-tray support.
- Desktop notification popups for new AniList notifications on Linux, macOS and Windows.
- Native charts for profile statistics (score/format/status distributions, genres, tags, staff, studios, voice actors and years).
- Linux releases: `.deb`, `.rpm`, AppImage and tarball; Windows `.zip`, Inno Setup installer and MSIX bundle for Microsoft Store submission (x64 and arm64); macOS `.dmg` and `.tar.gz` `.app` bundle (Intel and Apple Silicon).
- AUR package `animoe-bin`.

### Licences

- AniMoe is released under the GNU General Public License v3.0 or later (`GPL-3.0-or-later`).
