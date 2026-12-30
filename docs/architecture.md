# AniMoe — Architecture

Status: **Design — awaiting approval. No implementation exists.**
Basis: `AGENTS.md` (binding), `docs/sonora-analysis.md` (Sonora reference study), two independent
architecture analyses (systems + UI) synthesized here. Sonora reference file/symbol citations are
carried through so every reference pattern is traceable.

Related documents: `docs/data-model.md`, `docs/api-design.md`, `docs/database-schema.md`,
`docs/implementation-roadmap.md`.

---

## 1. Product scope

Native desktop client for AniList (Rust + GPUI), supporting: Home dashboard, anime discovery,
manga discovery, search, anime/manga details, user profile, anime/manga library, watch/reading
progress management, planning & completed lists, activity feed, notifications, settings,
authentication. Sonora is the architectural and UI/UX reference; music-specific concepts are
translated, never copied (per AGENTS.md "Reference Integrity").

## 2. Workspace & crate structure

Single repository, Cargo workspace, `members = ["crates/*"]`, exactly the AGENTS.md crate list.

| Crate | Responsibility | May depend on | **Must NEVER depend on** |
|---|---|---|---|
| `app` | Entry point (`main.rs`), GPUI bootstrap, window creation, tracing init, rustls provider install, asset source, platform hooks (single-instance, tray), **the only place OAuth client id and concrete wiring live** | everything (composition root) | — |
| `anilist` | **GPUI-free domain layer**: models, GraphQL client, operation traits, auth flow, rate limiter | tokio, reqwest, serde, tracing, thiserror, jiff | **gpui**, storage, state, ui, views, router, rusqlite |
| `storage` | **GPUI-free** SQLite persistence: `state.sqlite` + `cache.sqlite`, migrations, connection pool | rusqlite, serde, tracing | **gpui**, anilist (accepts generic serde-JSON rows), state, ui, views |
| `state` | GPUI entities per subsystem, `Io` runtime global, `Network` connectivity, `Toasts`, orchestration, offline mutation queue | gpui, anilist, storage, router, tokio, tracing | views, ui (except unavoidable shared shell needs — avoid), reqwest |
| `views` | Workspace shell, chrome (title bar, sidebar, toolbar), all screens, media-shaped shared components | gpui, state, ui, router, icons, input | **anilist**, storage, reqwest, tokio |
| `ui` | Design system: theme/metrics/motion/glass tokens + generic components | gpui, icons | **anilist, state, views, storage** — knows nothing of AniList |
| `router` | Flat `Destination` enum, `Navigation` history entity, free-function API | gpui | anilist, storage, views, state internals |
| `input` | `actions!` declarations, static shortcut table + scopes, user rebinds | gpui | anilist, storage, views |
| `icons` | SVG pack registry (Lucide base + packs), build-script embed, `icons::path()` | gpui | everything domain |

**Dependency direction (following the reference architecture):**

```
                    ┌───────────────────────────────┐
                    │  anilist (GPUI-free domain)   │
                    │  model/ · graph/ · ops/       │
                    │  queries/ · auth · throttle   │
                    └──────────────┬────────────────┘
                                   │ traits + models only
   views ────► state ──────────────┤
     │           │                 ▼
     │           ├──► storage (GPUI-free SQLite)
     │           ├──► router, input ──► ui ──► gpui
     │           └──► gpui
     ├──► router, input ──► ui
     └──► ui

   app (bin) ──► everything above (composition root; names concrete types)
```

- `ui` depends only on gpui/icons (it knows nothing of AniList domain types).
- `views` never touches GraphQL or reqwest; it calls methods on `state` entities.
- `anilist` and `storage` contain zero GPUI — keeping them extractable into a separate repo
  later if a mobile/CLI sibling ever appears (mechanical change; escape hatch preserved).

**Decision — single repo vs. Sonora's two-repo split:** workspace-internal `anilist` crate.
Sonora's split exists to share a core with an iOS app at one git rev with a two-PR cross-repo
workflow (`scripts/with-core.sh`); we have no sibling. Discipline is enforced by the forbidden
matrix, not the repo boundary. *Both independent analyses reached this conclusion.*

**Enforcement:** CI dependency lint (`cargo-deny`/`cargo-metadata` script) failing when `gpui`
appears in `anilist`'s/`storage`'s tree or `anilist` appears in `ui`/`views`/`router`/`input`/
`icons`; plus a CI grep check that no hardcoded colors/dimensions/timings appear in `views`.

## 3. State ownership

GPUI `Entity<T>` + a `Global` registry — following the reference model (`crates/state/src/lib.rs:302-362`),
*not* an Elm/Effect architecture. Entities are the runtime truth; SQLite is the cold restore.

**Registry global** `AniListApp` (`impl Global`), holding:

| Entity | Job | Reference analog |
|---|---|---|
| `Io` | Shared tokio runtime global (4 workers / 8 blocking), `spawn`/`spawn_blocking`, `Io::load(work, apply, cx)` helper | reference: `lib.rs:156-246,220-231` |
| `Session` | Auth state, token (keyring), `Viewer`, accounts, sign-in/out, token expiry watcher | `session.rs` |
| `Network` | Global connectivity: any screen's failure routes through `blamed/noted/settled`; emits `Reconnected` | `network.rs`, `lib.rs:278-300` (verified) |
| `Toasts` | Outcome queue (Plain/Done/Info/Warning/Failed/Loading) with action buttons, Undo | `toast.rs` |
| `Library` | User's anime+manga list entries — authoritative local state + offline mutation queue | `library.rs` |
| `Home` | Dashboard aggregates (continue-watching, airing today, trending, activity preview) | `home.rs` |
| `Discover` | Discover pages/paging — one entity per kind | `releases.rs` |
| `Search` (+ suggestions) | Query, results, suggestions; three views may share state | `search.rs` (three-Search pattern, `root.rs:326-339`) |
| `MediaDetail` | Peek→fetch→settle detail state; instant header from cache | `detail.rs` (`peek_album` pattern) |
| `Profile` | User stats, favorites | — |
| `Activity` | Feed + paging + post box | — |
| `Notifications` | Notification list, unread count (observed by chrome), mark-read | — |
| `Settings` | Preferences, debounced conflict-safe save | `settings.rs:3319-3458` |
| `Airing` | Airing-schedule refresh daemon | new |
| `Sync` | Mutation-queue drainer + reconciliation | new |
| `Images` | Poster/banner prefetch coordinator | `cover.rs`/`portraits.rs` |

**Canonical load pattern (project rule, reference `session.rs:866-883`):** work runs on
tokio via `io.spawn`; results applied through `Entity::update` ending in `cx.notify()`; the
`Task` handle is **stored in a field** so the next load cancels the previous by drop ("never
detach a data load"); generation counters detect stale async results (`playback.rs:444-446`
precedent); SQLite writes use `spawn_blocking`.

**Events:** mutating entities are `EventEmitter<E>` (`SessionEvent`, `LibraryEvent`,
`DetailEvent`, `Network::Reconnected`); consumers subscribe once at construction
(`cx.subscribe(...).detach()`); change-reads use `cx.observe`.

## 4. Navigation architecture

Flat `Destination` enum in `crates/router` (following the reference design, `router/src/lib.rs:386-414`), with
`MediaKind { Anime, Manga }` parameterizing shared variants — anime and manga screens are ~95%
identical, so split variants would double every view for no benefit:

```rust
pub enum Destination {
    Home,
    Discover(MediaKind),
    Search,                      // scope (all/anime/manga) is screen state, not identity
    Media(MediaKind, SharedString),
    Profile(SharedString),
    Library(MediaKind, LibraryTab),  // Current|Planning|Completed|Paused|Dropped|All
    Progress(MediaKind),             // fast +/− triage across entries in progress
    Activity,
    Notifications,
    Settings(SettingsPage),          // General|Appearance|Accounts|Sync|Keybinds|Storage|About
    SignIn,
    Fullscreen,                      // artwork lightbox — REPLACED, never stacked
}
```

- **History:** `Navigation { trail: Vec<Destination>, at, last_settings }` (`router/src/navigation.rs:9-16`)
  with `go/back/forward/replace/up` and free-function API (`router::init/navigate/replace/back/
  forward/up/open_settings`, `lib.rs:482-517`).
- **Stacked vs replaced:** sidebar/tile/search clicks stack (`go()` truncates forward history);
  `SignIn → Home` **replaces** (Back must never return to the auth gate); `Fullscreen` is
  replaced (reference `navigation.rs:44-52`); Library tab switches stack; `up()` gives loop-avoidant
  drill-out to the originating Library tab or Home.
- **Deep linking:** `link.rs` maps `anilist.co` URLs (`/anime/{id}`, `/manga/{id}`, `/user/{name}`,
  `/activity/{id}`) → `Option<Destination>` via the reference `follow() → Opened → destination(&Linked)`
  funnel (`main.rs:238-351`), batched 250 ms. OAuth callback redirects enter the same funnel.
- **Startup:** `router::init(start)` — saved last destination; `Destination::SignIn` when no
  valid session; saved destination re-applied post-sign-in.
- **Views are cached, not recreated:** long-lived screen entities in a `Screens` struct
  (`root.rs:66-96`) reused per navigation, so per-page state survives Back; `MediaView` uses a
  **bounded ring (depth 4)** keyed by `(kind, id)` — an extension over the reference's single detail
  slot, justified by media→related→media drilling.

## 5. Screen architecture (16 features)

Every feature pairs a view entity (Render) with a state entity (§3), built in `Root::new`
(`root.rs:299-366`); views call methods on state entities, never mutate directly (`root.rs:1218-1229`).

| Feature | View | State | Caching | Composes |
|---|---|---|---|---|
| 1 Home | `HomeView` | `Home` | long-lived | Deck shelves, Card, banner, Skeleton, Vacancy |
| 2/3 Discover anime/manga | `DiscoverView` (kind prop) | `Discover` ×2 | long-lived | Deck of MediaCards, Tabs, Filters |
| 4 Search | `SearchView` | `Search` + suggestions | long-lived | Input, Unfold+Cascade suggestions, Deck, Table |
| 5/6 Media details | `MediaView` (ring) | `MediaDetail` | on demand | Banner, MediaCard, Tabs, Menu, Modal, ProgressEditor, StatusChip |
| 7 Profile | `ProfileView` | `Profile` | `Option` | Avatar, Card, Deck, Tabs, Table |
| 8/9 Library | `LibraryView` (kind prop) | `Library` ×2 | long-lived | Table (list) + Deck (grid) dual mode, Filters, Tabs |
| 10/11 Progress | `ProgressView` (kind prop) | `Progress` | long-lived | Table with inline progress cells, Menu, Toast/Undo |
| 12 Planning/completed | Library tabs — no separate view | `Library` | — | — |
| 13 Activity | `ActivityView` | `Activity` | long-lived | Deck of activity cards, Skeleton, Vacancy |
| 14 Notifications | `NotificationsView` | `Notifications` | long-lived | Table/Deck, Badge, Vacancy |
| 15 Settings | `SettingsView` | `Settings` | long-lived | Form/Field, Switch, Radio, Dropdown, Kbd, shortcut table |
| 16 Authentication | `SignInView` | `SignIn` | persistent while visible | Card, Input (paste fallback), Button, Spinner |

SignIn lives in the Workspace with the sidebar hidden while `!signed_in`; `Root` observes
`Session` to clear screens on sign-out (reference `root.rs:263-282`).

## 6. Workspace shell & chrome

- **Title bar** (`chrome/title_bar.rs`): transparent `TitlebarOptions { appears_transparent,
  app_owns_titlebar_drag: true }` (reference `main.rs:511-650`), custom `WindowFrame`/`WindowControls`
  on Linux; back/forward/up trio; global search button; notification bell with unread badge;
  avatar menu.
- **Left sidebar** (`chrome/sidebar_left.rs` pattern): *Browse* (Home, Discover Anime/Manga,
  Search) · *My Lists* (Library Anime/Manga, Watch/Reading Progress) · *Social* (Activity,
  Notifications + badge) · *Bottom* (Profile, Settings, Sign in/out) · pinned media between
  sections reusing `ui/pin.rs` with `PinKind::{Anime, Manga}` (mechanism transfers, values don't).
- **Toolbar per screen:** title, in-page filter (`/`), grid/table view switcher, sort menu,
  screen actions.
- **Footing:** thin connectivity strip (24–28 px, collapses to a dot when online) replacing
  the reference player-bar footing — driven by `Network`.
- **Adaptive sidebar:** full ⇄ compact rail with fold crossfade; overlay slide + Shield in
  cramped windows (`sidebar_left.rs:862-869,997-1019`); drag-resize with midpoint snap
  (`chrome/mod.rs:216-241`).
- **Fullscreen shell:** artwork lightbox (banner/poster/character-image zoom, Escape closes) —
  follows the reference CoverViewer concept; no playback exists.
- **No right sidebar at launch;** AniList analogs (airing panel, notification peek) can come
  later via `ui/panel.rs` (`Side::Right`).

## 7. Component architecture

Split follows the reference architecture: **generic primitives in `ui`, media-shaped compositions in
`views/src/shared/`** (the reference keeps `track_card.rs`/`transport.rs` in `views/shared` for exactly
this reason).

**Component inventory from `crates/ui` (see `docs/sonora-analysis.md` §3.1 for the reference layout):** Button, Label,
Badge, Separator, Tooltip, Kbd, Spinner, Skeleton, Vacancy, Toast/Notice, Scroller+Scrollbar+
Glide, Switch, Checkbox, Radio, Dropdown/Picker, Modal, Popup/Menu (searchable), Panel, Table
(virtualized, delegate-driven), Deck (windowed virtualizer with prefetch), Input, Form, Tabs,
filters, drag/pin, Glass/Veil, Linger, WindowControls.

**Extensions (extend, don't duplicate):**

| Base | Extension | Crate |
|---|---|---|
| `artwork.rs` | Poster (2:3) / banner (16:5) / avatar variants + palette extraction hooks (URL builders stay in `views`/`anilist`) | `ui` |
| `card.rs` | `MediaCard` — poster + airing badge + progress ribbon + hover quick-status menu | `views/shared` |
| `table/` | Library columns via `TableDelegate`/`Listing` — no table fork | `views` |
| `badge.rs` | `StatusChip` (format/status colors) | `views/shared` |
| `filters.rs` | Season/Year pickers, score-range scrubber | `views/shared` |

**New components:** `ProgressBar` (determinate, generic → `ui`), `ProgressEditor` (−/+ buttons,
"Set to N" popover, episode tick grid, "Mark completed" → `views/shared`), `AiringCountdown`
(text-first chip), `ScoreInput` (per-user score format: 100-pt/10-pt/stars/smiley),
`DetailSkeleton`, `StatBlock`, `ListEditorModal` (status/progress/score/volumes/notes/private/
repeat).

**Media detail screen** (the richest; de-risked early in the roadmap):
peek→fetch→settle — header paints instantly from the SQLite cache (`peek_album` pattern),
full GraphQL payload fills after. Banner with gradient scrim, overlapping poster, title +
native title, StatusChips, mean-score Badge; sticky action row (list-status Picker,
ProgressEditor, ScoreInput, favorite heart, overflow Menu); airing strip (countdown + schedule
Table); Tabs (Overview · Characters & Staff · Related · Activity · Schedule); right-side Panel
for the user's entry summary. **A scrubber is wrong for discrete server-validated progress** —
ProgressEditor replaces the reference player transport with optimistic mutations + failure reverts + undo toasts.

## 8. Design tokens & theming

AniMoe's tokens live in four homes (`theme.rs`, `metrics.rs`, `motion.rs`, `glass.rs`), following the reference architecture's structure:

- **Colors:** ~35 `Hsla` Theme fields reused; add list-status colors derived from existing
  `success/info/warning/error` tokens (Theme fields, not hardcoded — tinting/contrast machinery
  operates on Theme colors). Default accent = AniList blue, token-driven.
- **Metrics:** keep everything; music-specific entries replaced — `player_bar (76)` →
  `status_strip (28)`, `cover (140)` → `poster (140)` (height 1.4×, 2:3), add `banner_height`.
  Keep `zoom()/roomy()` row scaling, `Rounding` (0/6/10/20 px), `Text` ratios, global scale
  0.5–2.0, `snapped()`/`tucked()`.
- **Motion:** keep `CONTROL/QUICK/BASE/SLOW/DIM`, `PRESS_SCALE(_CARD)`, `Springs`, `Pace`,
  `Stillness` (reduce-motion) unchanged.
- **Theming:** `ThemeKind::{System,Dark,Light}` + `Look` + `Theme::for_look()` + `assets/themes/`
  JSON; dark default; animated 320 ms palette crossfade (`Theme::fade`).
- **Content-driven accent (opt-out setting, default on):** implement `CoverPalette`/`cover_fill()`/
  `tinted()` (`theme.rs:547-717`) — extract the viewed media's poster/banner palette and wash the
  workspace at fixed strengths (`SURFACE_TINT 0.5`, `BORDER_TINT 0.4`, `TEXT_TINT 0.12`) with the
  WCAG ≥4.5 `readable_muted()` lift. Sequenced *after* page entrance completes.
- **Typography:** Inter (Regular/Medium/SemiBold/Bold/Italic) embedded by build script,
  `rem_size = theme.font_size` (reference `assets.rs:44-51`, `main.rs:140`).

## 9. Animation plan

Every mechanism below follows the reference motion design, adapted for AniMoe's screens; the flashy
music-specific effects (`Flight`, `Sparkle`, visualizer) are not included.

| Where | Mechanism | Reference note |
|---|---|---|
| Page transitions | `Entrance` veil + background-color scrim over cached page; opacity path only on transparent windows; cleanup task | `motion.rs:225-243`, `workspace.rs:215-246,441-479` |
| Grid/table entrance | `Cascade` staggered surfacing, keyed per row (only new rows animate) | `unfold.rs:12-96` |
| Sidebar slide/fold | `Sprung` spring via `SidebarResize.slides` + fold crossfade + overlay/Shield | `workspace.rs:24-89,653-713`, `sidebar_left.rs:862-869` |
| Modals | `Rising` entrance + `Linger` exit + `EscapeGuard` + `ModalFocus` | `modal.rs:355-371,505`, `linger.rs` |
| Hover/press | `Glow` (100 ms eased out) + `Pressing` (0.96/0.975 scale) | `motion.rs:566-591,717-811` |
| Theme + accent crossfade | `Theme::fade` palette mixing, 320 ms | `theme.rs:921-950` |
| Collapsible description | `Unfold` height spring | `unfold.rs:101-165` |
| Scroll | `Glide` + floating `return_top` | existing |

Countdown chips do **not** animate. Performance discipline follows the reference rules: blur gated behind
`blurring(cx)` with flat-fill fallbacks (`glass.rs:23-29`); blur fades by opacity of the blurred
copy, never blur width (`glass.rs:96-97`); `view.cached` with explicit invalidation rules
(`workspace.rs:443-479`); `request_animation_frame` only while a motion runs; reduce-motion
honored globally (`Stillness`).

**Motion-audit strengthening deltas (Dec 2026, §16 record).** Beyond the reference implementation,
reduce-motion gates were added where the reference animates unconditionally:

- `Theme::fade` snaps to the target palette under `reduce_motion` instead of crossfading
  (`theme.rs:945-951`).
- `Glide` lands a running glide on its target at once under `reduce_motion`, including glides
  started before the setting flipped (`glide.rs:271-281`); `Scrollbar`/`tabs` rail glide follow
  the same rule (`scrollbar.rs:386`, `tabs.rs:316`).
- The input focus ring snaps: `animates(cx)` gates the frame-by-frame ring draw while
  `Movement` state still turns (`input/element.rs:310-332`).
- The showcase motion demo honors the same rule: its `Entrance` replay lands at zero hidden and
  requests no frames (`screens/showcase.rs:1514-1526`); verified by `motion-b-demo-*.png`.

**Skeleton → content standard.** A loading skeleton occupies the final slot: the content view is
swapped in place when data arrives, with **no page entrance** for the swap (the entrance belongs
to navigation only — `Root::moved` is the sole `reveal_content` caller, `root.rs:254-269`).
Rows inside an opening `Unfold` animate as keyed `Cascade` rows (`unfold.rs`), and everything in
the slot obeys `Stillness` (reduce-motion lands the swap instantly). The placeholder screen and
the showcase observe the `Chrome` entity for the slide (`placeholder.rs:21-22`,
`showcase.rs:127-128`).

**Sidebar slide pacing.** The slide uses the reference `SLIDE` motion token: `spring(paced(SLIDE), 0)`
with `SLIDE = 200 ms`, critically damped, `SLIDE_REST = 0.5 px` (`workspace.rs:15-21,371-376`) —
longer than a quick interaction so the page keeps up with the panel.

**Toast stack.** The toast layer is `Linger`-only (`STAY`/`STAY_FAILED`, 4 s/8 s at
`chrome/toasts.rs:13-14`, are dwell policy, not transition motion, and are exempt from the
views duration rule); the audit's simplification pass was accepted-minimal and recorded there.

## 10. Interaction

- **Shortcut architecture** (following the reference design, `input/src/shortcuts.rs:139-419`): static
  `SHORTCUTS` table with id, English description, settings Section, `Scope`
  (`Anywhere`/`AwayFromText`/`Browsing`), per-platform defaults; context predicates like
  `"Workspace && !Input"`; **plain keys always scoped away from text inputs**
  (`shortcuts.rs:127-137`); full user-rebind UI with key-stealing dedupe (`:475-538`).
  Draft defaults: navigation `alt-left/right/up` (`cmd-[`/`]`/`\`), `/` search focus,
  `ctrl-f` filter, `ctrl-,` settings, `ctrl-b` sidebar, `+`/`−` progress, `e` edit entry,
  `s` score, `f` favorite, `F5`/`cmd-r` refresh, `?` shortcut overlay. Table keeps its own
  `TABLE_CONTEXT` bindings.
- **Context menus on media tiles** (Popup + searchable Menu): open details · set status
  (submenu + checkmark) · score · progress · favorite · pin to sidebar · open on AniList.
- **Search:** Input observed → suggestions entity (debounce in the *state* layer) → Unfold box
  with Cascade rows, keyboard pick-walk, Escape dismisses, Enter submits.
- **Focus:** per-view FocusHandles, pending-focus queue per destination (`root.rs:174-214`),
  `ModalFocus` save/restore, `FocusFallback` for menus; a11y `role`/`aria_*` on every
  interactive element + debug_assert for unnamed buttons (`button.rs:819-822`).
- **Scroll:** Scroller fade bands + Glide + floating back-to-top; two-finger swipe history
  (`ui/swipe.rs`, REACH 150 px, drift guard 30 px). Window-wide middle-scroll ownership was
  moved to `Root` (five handlers: capture-any mouse down/up, mouse-up-out, Escape capture, mouse
  move — `root.rs:458-487`), so a press/release/escape sequence cancels a middle-scroll from any
  surface; `return_top` stands by on both the sidebar and the showcase (`sidebar_left.rs:481`,
  `showcase.rs:1427`).
- **Chrome contract (motion audit, Dec 2026):** every screen that renders inside the workspace
  must observe the `Chrome` entity (`Chrome::entity(cx)` + `cx.observe`, see §6) so it re-lays
  out as the sidebar slides or the window resizes; a screen that skips it keeps a stale page
  width until an unrelated repaint. `ShowcaseView` and `PlaceholderView` comply; the sign-in
  gate renders behind the bare workspace and needs it not.

## 11. Error handling

- `anyhow::Result` at crate boundaries with lowercase `.context()`; typed `ApiError` inside
  `anilist` (see `docs/api-design.md`); inside state entities errors flatten to `String`
  reasons (`format!("{error:#}")`) stored for page error states — reference pattern.
- **Display pipeline:** uniform 4-state contract for all screens via a shared
  `views/src/shared/page.rs` helper — Loading (screen-shaped Skeletons, no layout shift),
  Empty (Vacancy + hint + one primary action), Error (page error + Retry + optional
  "Open on AniList"), Offline/degraded (global `Network` flips the app offline on any screen's
  failure; cached content stays visible with an "Updated X ago" stale chip; `Reconnected`
  re-triggers subscribed screens, reference `root.rs:294-297`).
- **Toasts:** outcome severities + actions; list-mutation failures always toast with Retry;
  background refresh failures never toast (only `Network` state).
- **Stale-while-revalidate is the default read path:** cache-first reads, network refresh after.
- **No `unwrap()` in production paths** — workspace clippy `unwrap_used = "warn"` on all
  targets (reference practice).

## 12. Background operations

Reference pattern: daemons are entities **held in the registry so they keep watching**
(`state/src/lib.rs:326-337` — "Nothing reads it; it is held so that it keeps watching").
All loops run on `Io`'s tokio runtime; signed-out daemons park by checking `Session` per tick.

| Daemon | Cadence | Job |
|---|---|---|
| `Airing` watcher | 60 s while countdowns on-screen (adaptive; stops when idle) | refresh next-airing entries; surface "episode aired" affordances |
| `Notifications` poll | 90 s focused / 10 min unfocused; immediate on reconnect | pull notifications, update badge; respects rate limiter |
| `Sync` | event-driven (on reconnect / queue push); backoff, max 5 attempts | drain mutation queue (`docs/database-schema.md` §4) |
| Cache pruning | launch + every 6 h | `DELETE … WHERE expires_at < now`; image sweep hourly inside the HTTP shim |
| Token expiry check | daily | warn T-14d; clean sign-out at expiry |
| Image prefetch | event-driven from views | next-page posters before scroll reaches them |
| Statistic refresh | daily | profile/home statistics |

Shutdown: `cx.on_app_quit` flushes debounced writes + WAL checkpoint (reference
`settings.rs:3383-3396`). Reconnect storms staggered with per-daemon jitter.

## 13. Logging (tracing — deliberate delta from the reference)

AGENTS.md mandates **tracing** where the reference uses `log`/`env_logger`. Design:
`tracing_subscriber` registry with a console layer (warn+) and a rotating disk layer (16 MiB cap,
per-subsystem `EnvFilter`, panic hook — following the reference mechanics in `crates/sonora/src/logging.rs:26-73`).
Subsystem prefixes become **spans** (`graphql`, `library`, `auth`) with `#[instrument]` on
operation methods. `tracing-log` bridges third-party `log` crates. **Redaction is two-sided:**
type-level `Redacted<T>` newtypes at the `anilist` boundary + a filter layer scrubbing message
fields (following the reference in `logging.rs:107-136`); GraphQL response bodies are never logged (huge, spoiler-y).

## 14. Risk register (consolidated)

| # | Risk | Severity | Mitigation |
|---|---|---|---|
| R1 | AniList rate limits (per-minute, Retry-After) under bursty UI | High | Token bucket + Retry-After drain; request coalescing; page TTL caches + SWR; stored-task dedupe; ≤2 throttled retries |
| R2 | AniList availability/latency degradation | High | Cache-first + SWR; `Network` global; page error states with retry; timeouts + single retry on dropped connections (reference `dropped()` rule) |
| R3 | OAuth Authorization Code Grant: browser dependency, 1-year **unrefreshable** token (AniList supports no refresh), exact-match redirect registration requirement (`http://localhost:2013/callback` must be registered verbatim), client secret shipped in a desktop binary | High | OS-browser + loopback relay (no-JS static callback page) + manual paste (token **or** code, incl. Auth Pin) triad; expiry watcher + T-14d toast; `ApiError::Auth` → clean sign-out; bind failures surface honestly (`AuthError::Bind`) and `REDIRECT_URI` in `crates/app/src/credential.rs` re-points the flow without code changes; secret mitigated at every observable boundary (zeroizing/redacted `ClientSecret`, redacted request bodies, sink scrubbing, no exchange redirects, sanitized failure details) — accepted, documented residual exposure |
| R4 | Token theft from logs/crash reports | High | `Redacted<T>` types + sink scrubbing layer + never log response bodies |
| R5 | Page-fetch storms (dashboard + detail + lists each paging) | Medium | Per-entity stored tasks (drop = cancel); 5 s dedup flights; page-size caps; SWR revisits don't refetch |
| R6 | Image-heavy UI performance (hundreds of 2:3 posters) | Med-High | 128 MiB disk cache + `Flight` coalescing (verified `http.rs:25,36,455-461`); Deck virtualization + `PREFETCH_REACH`; CDN small-size variants; blur gating; `view.cached` rules |
| R7 | GPUI fork pinning drift (fork-only APIs: `use_keyed_state`, `intercept_keystrokes`, `cached`, `HoverListenerMode`, `island()`, `backdrop_tint/saturate`) | Medium | Pin identical fork/rev `2fb8c01…` + `gpui_platform` (verified `Cargo.toml:65-66`, `Cargo.lock:2745-2747`); commit `Cargo.lock`; grep API usage against fork at implementation time |
| R8 | tracing adoption differs from the reference `log` stack | Low-Med | `tracing-log` bridge; console/disk split preserved; watch span overhead on hot paths |
| R9 | SQLite corruption/locking on odd filesystems | Medium | WAL + graceful fallback, `busy_timeout=5s`, pooled connections (verified reference numbers), single-writer via `spawn_blocking` |
| R10 | Schema drift (new enums/fields) breaking parses | Medium | Catch-all `#[serde(other)]` variants; `payload_json` columns; recorded-fixture tests |
| R11 | Offline mutation conflicts (entry edited on AniList meanwhile) | Medium | Dirty-flag + `server_updated_at` reconciliation; server-last-wins + diff toast; queue retention on failure |
| R12 | Dependency-boundary erosion over time | Medium | CI dependency-matrix lint + review rule; GPUI-free crates stay extractable |
| R13 | Huge user libraries (thousands of entries) | Medium | Storage-backed pagination + virtualized windows; never render an in-memory `Vec` whole |
| R14 | Airing math: time zones, DST, epoch timestamps | Medium | `jiff` + AniList epoch seconds; countdown recomputed on tick; DST test fixtures |
| R15 | A11y on virtualized tables + custom widgets | Medium | Follow the reference accessibility test approach; roles/focus order on ScoreInput/ProgressEditor ticks; contrast checks beyond `readable_muted` |
| R16 | Long-lived entity memory creep (10+ always-alive screens) | Low-Med | Sign-out clearing (reference `root.rs:263-282`); snapshot-style eviction; benchmark in Phase 4 |
| R17 | Keyring backends hanging in odd Linux environments | Low | Non-blocking keyring use + always-reachable 0600-file fallback |
| R18 | Poster palettes noisier than album art (worst-case dark covers) | Low | Saturation clamp 0.6–0.85 + WCAG lift already in the implementation; verify against worst cases |

## 15. Open questions (decisions needed before/while implementing)

1. **AniList OAuth client ID** — resolved as part of the Authorization Code Grant switch
   (Dec 2026): the grant question is settled (`authorization_code` is live upstream; the
   implicit design is superseded), and client id + secret are now **local build-time
   configuration** via `CLIENT_ID` / `CLIENT_SECRET` in `crates/app/src/credential.rs`
   (template `credential.example.rs`, validated by `crates/app/build.rs`) rather than a
   registration-for-distribution task. Still open for distribution: a shared production client registration
   (and its rate-limit tier) versus per-user registrations with the fixed
   `http://localhost:2013/callback` redirect.
2. **Webview fallback for auth** — the binding crate list has no `webview` crate; v1 uses
   OS-browser + loopback + manual paste. Adding a `webview` crate later, following the reference approach, is an
   AGENTS.md amendment — approve or defer.
3. **Multi-account** in v1 or later? (Schema supports it; entity wiring can defer.)
4. **Offline editing ambition** — mutation queue in v1, or read-only offline? (Queue design
   supports both; deferring removes `Sync` from early phases.)
5. **Sidebar sectioning** — `Library(Anime,…)` and `Library(Manga,…)` as one section or two?
   (Design assumes two rows.)
6. **MediaView ring depth** (proposal: 4) and whether related-media drilling truncates forward
   history.
7. **Domain terminology** — English-only for now; a later phase may add translated
   Watching/Planning/… terms.
8. **Mutation conflict policy** — last-write-wins via server `updatedAt`, or prompt the user?
9. **Single-instance / multi-window** — adopt Sonora's single-instance socket in v1?
10. **Content-driven accent default** — on by default (recommended) or opt-in?
11. **`Progress` as a distinct destination** vs a Library mode — keep separate (current design),
    demote if redundant after Phase 4 dogfooding.
12. **Notifications cadence** — 90 s focused polling acceptable, or manual-refresh only?
13. **GPUI fork delta audit** — commission the fork-vs-zed enumeration (Sonora study §8 item 2)
    before UI Phase 0, since fork-only APIs are load-bearing?
14. **Localization** — the app ships English-only; no localization layer for now.

## 16. Implementation record (Phase 0 + screens programme)

Deviations and decisions ratified while landing Phase 0, recorded so later phases inherit them
deliberately rather than rediscovering them:

- **`crates/embed` build-only helper crate.** Added outside the §2 crate list: it embeds the
  icon/asset files into the binaries at build time. It ships no runtime code
  and stays out of the dependency matrix.
- **Startup destination is `Destination::Showcase`.** Phase 0 launches into the design-system
  showcase so the design-system components can be inspected in the running app; the destination is
  removed when Home lands in Phase 1. *(Superseded by screens-programme Group A: startup is now
  `views::start_destination`; Showcase survives as an unlisted dev route.)*
- **Three ratified `ui` `lib.rs` deviations** from the frozen export list:
  `pub mod motion` (so `ui::motion::apply` is reachable for call sites that drive motion
  explicitly), `pub mod` for `input`/`form`/`menu` modules, and no `long_press` re-export.
- **ACCENT (`#02A9FF`) drives the theme.** It feeds selection, `table_active_border` and the
  `table_active` washes in both the dark and the light themes, instead of per-theme accent
  literals.
- **`palette::sampled` is `pub(crate)`.** Widened from private for the Phase-2 image pipeline,
  which will read sampled palettes across the `ui` crate.
- **`Artwork` is lean.** It ships without the HTTP fetch/image pipeline; Phase 1/2 swap the
  internals without changing the component API.
- **Toast dismiss timings live component-locally** in `chrome/toasts.rs` (4 s for the default
  severities, 8 s for `failed`) until shared motion tokens exist to hang them on.
- **Reduced `ui` inventory.** `table`, `deck`, `filters`, `pin`, `drag`, `panel` and `swipe`
  are deferred to Phase 4, where their screens land.

### Screens programme — Group A deltas (shell, navigation, sign-in)

- **The gate is a `Root` target, not a route guard.** Which view a destination shows is resolved
  from the live `Session` (`target(destination, signed_in)`); sign-out resets the trail to
  `SignIn`; navigation while signed out is guarded in `Root` (only the gate and the unlisted
  showcase open). No navigation middleware was added to `router`.
- **§5 row 16 delta: the `SignIn` screen's state entity is `Session` itself.** No
  `state::SignIn` entity exists; `SignInView` renders every arm straight from `SessionState` and
  mirrors nothing.
- **`SessionState::Authorizing(Authorization)` added** (`Browser` | `Paste`), replacing the
  bare `Authorizing`; `Session::can_sign_in()` and `anilist::AuthFlow::configured()` expose the
  client-id check without leaking the config.
- **`router::reset(destination, cx)` added**: clears the trail to a single entry and re-lands it
  as a navigation (`NavigationEvent::Moved`), used on sign-out and auth failure.
- **`Destination::Showcase` is unlisted and dev-shortcut only** (`ctrl/cmd-alt-shift-s`,
  registered in `input::shared()` outside the rebindable table); its retirement is scheduled
  for Group I (Settings/polish) rather than the Phase 1 Home landing.
- **Interim post-auth landing:** `SessionEvent::SignedIn` does not navigate; the `SignIn`
  destination keeps showing `SignInView`'s account arm (real viewer, real sign-out).
  `SignedIn → router::replace(Home)` is deferred to Group B, with the `target()` resolution
  flipping the account view away once signed in.
- **`views` now depends on `state`** (strict direction kept: `state` never sees `views`), and
  `state` gains a feature-gated `testkit` module (`dep:tempfile`, test-only) driving the
  headless auth harness through stubbed transports and seeded tokens.
- **Shell goes bare behind the gate:** `Workspace::set_bare` renders no sidebar and publishes
  empty chrome; `TitleBarOptions::gated` drops the sidebar toggle and the history trio, keeping
  window controls and the appearance toggle; the sidebar's bottom rows are session-aware —
  Profile and Settings, plus Sign out (row id `nav-sign-out`, label `app-sign-out`) only while
  signed in — and the Showcase and Sign-in rows are gone.
- **`views::start_destination(cx)`** resolves the opening destination from the session and the
  persisted `StartPage` preference (`state::StartPageStore`, kv row `app.start_page`): a
  signed-in session opens on the saved page — Home by default, else the anime/manga library or
  Search — and a signed-out one on the gate. `SessionEvent::SignedIn` replaces the gate
  destination with the same resolution, so a sign-in (or a completed restore) lands on the start
  page without leaving the gate in Back history.

### Auth switch (authorization code grant)

The sign-in flow was switched from the implicit grant to the **Authorization Code Grant**
(verified contract: `docs/api-design.md` §12; plan: the auth-code-switch implementation plan).
Deltas on top of everything above:

- **`anilist::auth` shape changes.** `TOKEN_URL` and `REDIRECT_URI`
  (`http://localhost:2013/callback`, fixed by user decision) are new constants;
  `RedirectMode::{Fixed, DynamicLocalhost}` (default = the fixed registered URI) replaces the
  bare redirect string; `AuthConfig` gains `client_secret: ClientSecret` + `redirect` and
  carries a hand-written redacted `Debug`; `AuthFlow` is now `Clone` and takes
  `(config, Arc<dyn Transport>)` — the exchange runs through the injected transport, outside
  the GraphQL pipeline (no retry/limiter/`Authorization` header; a retried exchange would burn
  the single-use code). `AuthError` gains `MissingClientSecret`, `StateMismatch`, `Denied`,
  `CodeMissing`, `ExchangeTransport`, `ExchangeFailed { status, detail }`, `Cancelled`
  (reused for `error=access_denied`); the old fragment-relay machinery (`FINISH_JS`,
  `/finish.js`, `POST /token` route, `parse_form_body`) is deleted — the relay serves a static
  no-JS "You can close this tab." page. The old `DEFAULT_REDIRECT_URI` (port 17842) constant
  is retired. New types: `ClientSecret` (zeroizing, redacted, non-serializable),
  `AuthorizationCode`, `AuthBegin` (`wait()` serves one callback), `PastedAuth::{Token, Code}`
  (paste accepts tokens **and** authorization codes, incl. Auth Pin).
- **`Session` deltas.** `sign_in` now runs begin → `AuthBegin::wait()` → `AuthFlow::exchange()`
  → `establish`; a `PendingAuth { url, redirect_uri }` field exposes
  `Session::authorize_url()` / `Session::authorize_redirect_uri()` (read-only; also lets the
  harness learn the URL without test-only code), cleared in every state transition;
  `sign_in_with_pasted` exchanges pasted codes before `establish`. `TokenRecord` schema is
  unchanged; `expires_at` now comes from the exchange response (precedence `expires` →
  `expires_in` → JWT `exp`).
- **Credential file configuration (`crates/app/src/credential.rs`).** Copy
  `crates/app/src/credential.example.rs` to `credential.rs` and fill in `CLIENT_ID` (required
  for browser sign-in), `CLIENT_SECRET` (required for browser sign-in; memory-only at runtime,
  never persisted or logged), and `REDIRECT_URI` (must match the AniList registration
  byte-for-byte). `crates/app/build.rs` panics before compiling when the file is missing or any
  value is empty or still holds a placeholder (the example markers `YOUR_*` or the bundled dev
  placeholders). The client secret never reaches logs: `HttpRequest`/`HttpResponse`
  `Debug` redact bodies, and the tracing sink scrub markers were extended with
  `client_secret=`, `"client_secret":"` and `code=`.
- **testkit.** `Setup` replaces `redirect_uri: String` with `redirect: RedirectMode` (default =
  the registered fixed URI) and gains `client_secret: Option<String>`; the stub transport
  answers both the GraphQL endpoint and `TOKEN_URL`, with a `NetworkStub::ExchangeRejected`
  leg; testkit-owned `RecordedRequest { url, headers, body }` recording plus
  `exchange_request()` / `graphql_request_count()` helpers keep `views` anilist-free.
- **Fix-forward found by the harness.** `state::Io::load` work is now cancelled on drop
  (`AbortOnDrop` abort guard in `crates/state/src/io.rs`) — a cancelled sign-in no longer keeps
  its relay bound until the callback timeout; and the relay listener binds through `socket2`
  with `SO_REUSEADDR` (new `socket2 0.6` workspace dep, used only by `crates/anilist`) so
  re-binding the fixed port 2013 succeeds after a cancelled sign-in.
- **Scope note.** Sign-in view arms and the six `SessionState` states are unchanged; only copy
  deltas (`auth-unconfigured-detail` now covers the missing secret; paste copy mentions codes).

### Motion & interaction audit deltas (Dec 2026)

Audit of §9–§10 against the reference, fixed in two workstreams; full evidence in
`docs/implementation-roadmap.md` ("Motion & interaction audit").

- **M1 (ui crate):** reduce-motion gates added to `Theme::fade`, the input focus ring, and
  `Glide` (+ scrollbar/tab rail); modal close button made hoverless; `ModalFocus` owns the
  demo-dialog focus (opening takes it, every close hands it back — `root.rs:349-390`).
- **M2 (views crate):** `FocusFallback` wired through `Root` (`root.rs:146-153,240-249,420-422`);
  middle-scroll moved window-wide into `Root`; media-card hover overlay painted last in the
  poster stack with `cursor_pointer` and an always-present 1 px border (selection never shifts
  content — `media_card.rs:246-294`); cramped overlay-slide geometry fixed — the workspace maps
  the page/header through `place` (`left(-overlay_width).right_0()`) against the panel-offset
  wrapper (`ml(overlay_width)`), so the page keeps its full width while the panel floats over it
  (`workspace.rs:214-243,284-343`); the slide springs on `paced(200 ms)` (SLIDE token);
  sidebar `return_top`; session-flip resets any in-flight transition (`root.rs:274-287`);
  screens observe `Chrome`; showcase entrance demo and hint states frozen under reduce-motion.
- **Verification:** `crates/views/tests/motion.rs` — seven headless frame tests (entrance veil
  lift, reduced-motion landings, 200 ms mid-frames, overlay page-stillness strips, theme fade
  progression + snap, resize reflow + cramped engagement, focus fallback). PNGs under
  `/tmp/opencode/motion-*.png`. Gate: fmt/check/test/clippy green; workspace 238 passed
  (231 baseline + 7 motion), 0 failed.
- **Outstanding:** the OS reduce-motion live-flip and window-activation re-probe (audit P2 item
  13) is **not implemented** — `Root::observe_window_appearance` re-probes theme kind and blur
  only (`root.rs:157-171`); a late XDG settings flip lands only on the next `Stillness::System`
  re-apply (`Appearance::motion`). Owner: `root.rs`. All manual/live feel items (hover/press,
  modal rise/dismiss, toast dwell, glide momentum, grip drag, Shield) remain on the checklist.

### Library screen group deltas (Dec 2026)

The anime Library screen landed (`crates/views/src/screens/library.rs`): a status-tabbed page
over the `state::Library` entity with a virtualized cover grid (`ui::Deck`), a sortable table
(`ui::TableState` over a `LibrarySource`), an entry editor modal, and the
loading/failed/empty states. Record so later groups inherit the decisions:

- **Domain types reach views directly.** `state`'s public surface exports the `Library` entity
  and its edit vocabulary but not the wire model types (`MediaId`, `MediaListStatus`,
  `MediaListEntry`, `Score`); the `state::library` module is private, so `views` gained a direct
  `anilist` dependency and reads `anilist::model` types for them. Domain models stay
  presentation-free; views still hold no GraphQL client.
- **`MediaCard::progress(done, total: Option<u32>)`** changed shape: a known non-zero total
  counts on a `ProgressBar` (`media-progress-{episodes,chapters}`), an unknown or zero total says
  the bare count in words (`media-progress-{episodes,chapters}-count`). `MediaCard::tile_height`
  pins the rendered minimal-card height (poster ratio + padded title line at `relative(1.25)`)
  so `Deck` rows match painted tiles exactly; the grid passes `poster` width explicitly. The two
  dead-code allows on `cover`/`width` are retired (see `known-issues.md` §7).
- **`router::LibraryTab` gains `Repeating`** (id `repeating`, key `status-repeating`, `ALL` is 7
  tabs); `Destination::same_section` now groups Library tabs by media kind, so every anime tab
  lights the one anime Library sidebar row and never the manga row.
- **`input::LIBRARY_CONTEXT`** (`"Library"`) is the Library root's key context. Fixed bindings
  (not in the rebindable `SHORTCUTS` table): the `TABLE_CONTEXT` set — `down/up` (+shift) →
  `ui::TableSelectNext/TableSelectPrevious`, `pagedown/pageup` (+shift) → `PageDown/PageUp`,
  `home/end` (+shift) → `SelectFirst/SelectLast`, `cmd-a`/`ctrl-a` → `SelectAllRows`, `enter` →
  `Activate`, `escape` → `Deselect`, plus macOS `cmd-up/down` (+shift-cmd) → first/last; and the
  Library set, heard only away from table/field/menu/form — `up`/`down` →
  `Previous/NextLibraryStatus`, `ctrl-shift-v` + `cmd-shift-v` → `ToggleLibraryView`.
- **Sort is owned by the `Library` entity, mirrored one way.** `sync_table` pushes the library's
  `sort`/`order` into the table only when they differ; header clicks map back through
  `TableEvent::SortChanged` → `Library::set_sorting`. Re-selecting the sort Picker's current
  column flips its direction (the header-click rule). The table's columns follow the plan:
  cover (thumb) + title fill 0.55, status 112 px on the `All` tab only, progress 110 px right,
  score 64 px right, updated 112 px hidden-optional (folds under the title when rows stack).
- **The editor commits as a pure `EntryEdit`.** Status picker, progress field with −/+ steppers
  (clamped 0..=episodes/chapters when known), and a raw 0–100 score field where an empty field
  commits a Clear (`Score(0)` is a value, never a clear). Enter commits and Escape cancels
  through the modal's form context; navigation away dismisses. The status `Picker`'s menu layers
  correctly above the modal (capture `library-editor-menu.png`) — no segmented fallback needed.
- **Scores are raw 0–100 integers (`POINT_100`).** The editor and the table render and parse
  them as plain integers; no 10-point presentation scale this pass.
- **Cover prefetch runs through `ui`'s Deck/Table `Prefetch` reach, which is a shim**: the
  artwork pipeline is still stubbed (`anilist` KI-07/KI-18), so covers render as fallback glyphs
  and the prefetch pass finds nothing to load. The wiring is in place for Phase 2 to fill it.
- **No SQLite cache or offline save queue this pass.** The library is network state only
  (`Library::save_entry` → `ListOps::save_entry`, online); the storage queue and collection
  caching stay recorded under KI-05/KI-06 for the sync group.
- **Harness:** `crates/views/tests/library.rs` — ten state-driven tests (grid dark/light,
  sub-nav counts + tab walk + Back, empty-tab vacancy, table toggle + sort mirroring, rejected
  save revert + toast, accepted save mutation shape + display-field merge, failed collection
  retry + reconnect recovery, loading skeletons in both modes, route mapping + editor dismissed
  on navigation, 2000-entry virtualization smoke). PNGs under `/tmp/opencode/library-*.png`.
  Gate: fmt/check/test/clippy `-D warnings` green; i18n coverage pin moved 176 → 225 with the
  new Library/editor keys and the now-consumed shared keys.

#### Remediation record (V1/V2 verification, Dec 2026)

- **The grid follows the entity's sort (V2 F1).** `LibraryData::apply_sort` re-places `entries`
  and rebuilds the `by_status` buckets under the current `sort`/`order` using the shared
  `compare`; the `Library` entity calls it on load, on `set_sort`/`set_sorting`, and after
  every data mutation (optimistic apply, revert, merge) — so `entry_at` (the grid's cards and
  the table's rows) always reads in the entity's sort, never collection insertion order.
  `TableSource::compare` keeps delegating to the same `compare` for header-click ordering; the
  sort sync stays loop-free because `sync_table` pushes the sorting into the table only on
  difference and `set_sorting` mutates only on difference. State tests pin the Title sort and
  the bump/revert dance under the Updated sort.
- **`views` is anilist-free (V2 recommendation (b)).** `state`'s public surface re-exports the
  domain vocabulary a view names — `MediaId`, `MediaListEntry`, `MediaListStatus`, `Score`
  (already re-exported internally by `state::library`) — and the Library screen plus both
  library harnesses read them from `state::`; the `views → anilist` dependency is removed.
  Supersedes the "Domain types reach views directly" delta above. Matrix check:
  `cargo tree -p views --depth 1` lists gpui, icons, input, log, router, state, ui —
  no `anilist`. Dependency direction otherwise unchanged (`state` still depends on `anilist`).
- **The editor's stepper buttons disable at their clamps (V2 F3).** The editor render parses
  the progress field's current text each frame: minus is disabled at 0, plus is disabled at
  the known total — so typing "0" disables minus immediately, not only after a step press.
- **Harness capture fix (V2 F2).** `a_rejected_save_reverts_and_toasts_once` settles (forced
  redraw) before its capture, matching the verifier's
  `the_revert_repaints_once_the_frame_is_forced`. The i18n coverage pin moves 225 → 226 for
  the now-listed `common-unknown` key.

#### Library feature additions (Dec 2026)

- **List-entry editor.** `crates/views/src/screens/library.rs` and `library/editor.rs` edit one
  entry: status, progress (−/+ steppers), raw 0–100 score, repeat, Started and Finished dates
  (`ui::DatePicker` over `ui::Date`; clearing a date sends a clear), Notes (`ui::TextArea`),
  custom-list checkboxes, and the Private and Hidden-from-status-lists flags. The commit is a
  pure `state::EntryEdit` of `Patch` fields: an unchanged field is omitted, a cleared field is
  sent as null, and `customLists` is sent only when the user changed it.
- **Right-click menu.** `crates/views/src/shared/context_menu.rs` builds one menu for cover cards
  and table rows. Items: Details (listed, disabled), Save Cover Image (native save dialog; a
  failure raises a toast), Copy Link, Open in Browser. Cover saving lives in `state/src/cover.rs`.
- **Offline filter dialog.** `crates/views/src/screens/library_filter.rs` edits a draft
  `state::LibraryFilter`; Apply hands it to `Library::set_filter`, while Cancel, Escape and the
  backdrop discard it. Titles group: format, season, year, genre. Your list group: custom list,
  progress state, score range. Privacy group: private, hidden. Values in one group are OR-ed,
  groups are AND-ed, an empty group constrains nothing, and a score bound excludes unscored
  entries. The filter is kept in memory across loads, like the sort; it is not persisted.
- **Server and offline split.** Network: the collection fetch (`Collection` query, one call per
  chunk) and the save and delete mutations (`Library::save_entry`). No request: the status tabs
  and counts, sort (`LibraryData::apply_sort`), the filter dialog and its predicate, and the
  grid/table toggle. Changing a filter or sort never touches the network.
- **Chunked collection loading.** `state::library::fetch_collection` requests chunks 1, 2, …
  with `perChunk` 500 (`anilist::queries::list::COLLECTION_PER_CHUNK`), stops when `hasNextChunk`
  is false, and merges groups by name, custom-list flag, split flag and status. A load may follow
  at most 40 chunks (20,000 entries); a list that runs past the cap fails the load as an error,
  never a partial list.
- **Known limits.** Details is listed but not implemented. The Save Cover native dialog has not
  been verified headlessly. Advanced scores and priority are not included; scores are raw
  0–100 integers only.

#### Library filter combos, year slider and sorts (Dec 2026)

- **Multi-select combobox.** `ui::MultiSelect` (`crates/ui/src/multi_select.rs`) is a trigger
  button that names its group and shows the state as a badge ("Any", the single chosen label
  or "N selected"), opening a searchable menu of checkable rows (`MenuSearch` + `MenuItem`
  rows that stay open) with a clear row for the group. It works nested inside the filter
  modal, sharing the screen's `Popovers` group. The filter dialog uses it for Format, Media
  status (the media's own release status), Genre, Tags and Country; values within a group
  still OR, groups still AND, and an empty group constrains nothing.
- **Year range slider.** `ui::RangeSlider` (`crates/ui/src/range_slider.rs`) replaces the year
  checkbox grid: a two-thumb track over the season years the loaded collection spans, with
  From/To readouts and a reset to "Any". Quads only; arrows step the keyboard's thumb by one
  year; a thumb never passes the other; open ends mean no bound (`LibraryFilter::year_min`/
  `year_max` replace the old `years` set).
- **Sort options.** The header picker lists Title, Score, Progress, Last updated, Last added,
  Start date, Completed date, Release date, Weighted score, Popularity (`LibrarySort::CHOICES`;
  the table's column headers are unchanged and `LibrarySort::ALL` still names them). Data
  sources: `MediaListEntry.createdAt` (kept on the entry; the save mutation never sends it),
  `startedAt`/`completedAt` (already on the model), `Media.startDate`, `Media.averageScore`
  (the schema's weighted average score — MediaList carries no per-entry weighted score) and
  `Media.popularity`. New sorts default to descending and respect the picker's direction;
  sorting stays offline.
- **Query additions.** The collection query now selects, on `media`: `tags { name category
  isAdult }`, `status`, `countryOfOrigin`, `startDate { year month day }`, `averageScore` and
  `popularity`; adult tags are listed, not hidden. `ListEntryMedia` carries them with serde
  defaults, so cached entries written before the fields keep parsing; `MediaListEntry` gains
  `createdAt` the same way. The save mutation is unchanged.
