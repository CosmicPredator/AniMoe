# Changelog

All notable changes to AniMoe are documented here.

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
- Linux releases: `.deb`, `.rpm`, AppImage and tarball; Windows `.zip` and Inno Setup installer (x64 and arm64); macOS `.dmg` and `.tar.gz` `.app` bundle (Intel and Apple Silicon).
- AUR package `animoe-bin` and WinGet manifest publishing.

### Licences

- AniMoe is released under the GNU General Public License v3.0 or later (`GPL-3.0-or-later`).
