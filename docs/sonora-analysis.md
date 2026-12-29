# Sonora Architectural Analysis

**Reference:** https://github.com/sonorahq/sonora (app repo, v0.55.1)
**Shared core:** https://github.com/sonorahq/sonora-core
**GPUI fork:** https://github.com/sonorahq/gpui

> Method: both source trees were cloned and read directly (not from READMEs). Every
> finding below carries the source file path and the relevant symbols. Clones live at
> `/tmp/opencode/sonora-study-arch` and `/tmp/opencode/sonora-study-ui` for re-inspection.
> Key facts (GPUI revision, toolchain, workspace members, GPUI-free core) were re-verified
> against `Cargo.toml`, `Cargo.lock`, and the core manifests after the reports arrived.

---

## 0. The most important structural fact: the two-repo split

As of commit `20a045f` (2026-12-22, *"refactor: take the shared crates from sonora-core (#2505)"*),
Sonora is **two repositories**:

- **App repo (`sonorahq/sonora`)** — UI-side crates only: `cli, embed, i18n, icons, input,
  router, sonora (bin), state, ui, views, webview` (verified: workspace `members = ["crates/*"]`).
- **`sonorahq/sonora-core`** — everything *without* a UI toolkit: providers, playback engine,
  storage, domain rules (`logic`, `archive`, `music`, `sound`, `engine`, one crate per provider,
  `storage`, `lyrics`, `scrobble`, `agent`, …). Pinned by **one shared git rev** for all crates —
  the comment in the app's `Cargo.toml` says: *"The crates every Sonora app shares, all at one
  revision of sonorahq/sonora-core. Move them together."*

Verified: **`grep -rn gpui sonora-core/crates/*/Cargo.toml → 0 matches.** The API/domain layer
is completely GPUI-free. The *application* layer (`state`) is what wraps it in GPUI entities.

The app repo's own `AGENTS.md` is the engineering handbook: dependency direction, token rules,
a11y rules, test rules, commit/PR format, and the cross-repo workflow
(`scripts/with-core.sh` vendors a core checkout; the core PR lands first, then both revs move).
This document is the single highest-value artifact to mirror for the AniList project.

---

## 1. Technology inventory

| Item | Value | Source |
|---|---|---|
| Language / edition | Rust, edition **2024**, resolver 3 | `Cargo.toml` `[workspace.package]` |
| Toolchain | **1.100.0 pinned**, profile minimal; cargo, rustc, rustfmt, clippy, rust-analyzer, rust-src | `rust-toolchain.toml` (verified: `channel = "1.100.0"`) |
| App version | 0.55.1, GPL-3.0-or-later | `Cargo.toml` |
| **GPUI** | `gpui` 0.3.0, git `https://github.com/sonorahq/gpui`, **rev `863918372b0be02a0034968acaaf3ae2c1238dd0`** — identical in `Cargo.lock` | root `Cargo.toml:65-66`, `Cargo.lock:2745-2747` (verified) |
| `gpui_platform` | Second crate of the same fork at the same rev; selects the platform backend. Sonora enables `font-kit`, `wayland`, `x11` | fork `crates/gpui_platform/Cargo.toml` |
| Shared core | All sonora-core crates pinned to rev `6b7ee9c56896c8032da450e785045d3d6fa38a62` | root `Cargo.toml:13-23` (verified) |
| Async runtime | `tokio 1.54` (rt-multi-thread, net, fs, io-util, macros, process, sync, time) | root `Cargo.toml` |
| HTTP | `reqwest 0.13` (gzip/brotli/deflate, json, rustls-no-provider, socks); `rustls` + ring provider installed at startup before any client is built | root `Cargo.toml`; `crates/sonora/src/main.rs:113-118` |
| Storage | **`rusqlite 0.44` (bundled)** — no sqlx/diesel; hand-written SQL, WAL mode | root `Cargo.toml`; `sonora-core/crates/storage/src/lib.rs` |
| Serialization | `serde 1.0` (derive, rc), `serde_json` (raw_value) | root `Cargo.toml` |
| Logging | **`log 0.4` + `env_logger 0.11` — NOT tracing.** Dual-target console+rotating disk logger; secrets scrubbed via a `Redacted` wrapper | `crates/sonora/src/logging.rs` |
| Localization | `fluent-bundle 0.16` (hand-rolled `t!` macro, no full fluent-rs stack), `.ftl` embedded by build script | `crates/i18n/src/lib.rs`, `build.rs` |
| Time | `jiff 1.0` (not chrono) | root `Cargo.toml` |
| Platform | Linux: `zbus 5`, `ashpd` (portals), `ksni`/`tray-icon`, `x11rb`; macOS: `objc2-*`, `block2`; Windows: `windows`, `windows-sys`, `winresource`, `webview2-com`; single-instance: `interprocess 2.4` | root `Cargo.toml`, `crates/sonora/src/*` |
| Image | `image 0.25` (jpeg/png/webp), `fast_image_resize`, `resvg` (Windows) | root `Cargo.toml` |
| Other | `moka 0.12` (TTL cache), `notify 9` (fs watcher), `discord-rich-presence`, `mpris-server`, `souvlaki`, `sha2`, `dirs`, `futures`, `async-trait`, `clap 4`, `qrcodegen` | root `Cargo.toml` |
| Build/packaging | Nix flake (crane + rust-overlay, cachix binaries), Flatpak / AUR / Inno Windows installer / NixOS modules | `flake.nix`, `packaging/*`, `.github/` |
| Lock file size | 969 packages | `Cargo.lock` |

**Forked/pinned upstreams via `[patch.crates-io]`** (root `Cargo.toml`): `symphonia` (11 crates,
from `sonorahq/Symphonia` — *"so the codec traits rodio and Sonora share stay one type"*),
`rodio`, `cpal`, `pulseaudio`, `opensubsonic` — each fork documented with the upstream PR it
cherry-picks. `[patch]` only reaches the workspace it is written in, so it is deliberately
duplicated in sonora-core.

**Compile profiles** (root `Cargo.toml`): release = thin LTO, `codegen-units=1`, strip debuginfo;
dev = `line-tables-only` (comment: full debug info cost ~30% more CPU); `ui`/`views` get
`opt-level=2` in dev; the real-time audio path gets `opt-level=3` in dev. *(Audio-path overrides
are music-specific; the UI-in-dev opt-level=2 idea is transferable.)*

---

## 2. Architecture

### 2.1 Application lifecycle

Cited from `crates/sonora/src/main.rs`:

1. `main()` (`main.rs:63-118`): allocator tuning (`memory::tune`) → `agent::introduce` (app
   version, not shared-crate version) → early exits for webview probe / CDM host re-exec /
   CLI dispatch over the single-instance socket → `logging::init()` → `single::claim()` →
   staged-update handoff → **`rustls` ring provider installed before any reqwest client is
   built** (`main.rs:113-118`) → `state::Io::new()` builds the shared tokio runtime.
2. GPUI bootstrap (`main.rs:128-136`): `gpui_platform::application()` + `.with_assets(assets::Assets)`
   + `.with_http_client(Arc::new(http::Client::new(io.handle())))`. The custom `http::Client`
   (`crates/sonora/src/http.rs`) implements GPUI's `HttpClient` over reqwest and adds a **128 MiB
   disk image cache plus request coalescing** (`Flight = Shared<BoxFuture>` — concurrent requests
   for one URL share one flight). GPUI's own HTTP layer is bypassed.
3. Inside `app.run` (`main.rs:137-294`): load fonts → `storage::Database::standard()` → build
   providers as `Arc<dyn MusicProvider>` → **`state::init(...)`** constructs ~40 GPUI entities in
   explicit order and wires them with `cx.subscribe`/`cx.observe` (`crates/state/src/lib.rs:364-610`)
   → platform hooks (tray, window shapes) → `router::init(start, cx)` from saved startup screen
   → `i18n::set`, `icons::set`, `ui::motion::apply`, `ui::Theme::init` → `open_window(cx)`
   (`main.rs:579-670`, awaited with `cx.spawn` since *"Sonora cannot run without it"*) →
   `session.restore(cx)` → open-URL/CLI/file subscriptions batched with a 250 ms coalescing window.
4. **Running:** no per-frame app-level work; long-lived background daemons are entities kept
   alive purely by being stored in the `Sonora` global (`state/src/lib.rs:326-337`:
   *"Nothing reads it; it is held so that it keeps watching"*).
5. **Shutdown:** `cx.on_app_quit` — `AppSettings::save_state_on_quit` flushes debounced runtime
   state synchronously (`settings.rs:3383-3396`); `Playback` drops the engine and returns a
   stopped-future (`playback.rs:464-468`).

### 2.2 State management

**Model: GPUI `Entity<T>` + a `Global` registry — *not* an Elm/Effect architecture.** There is
no Effect enum (the only `Effect` symbol is a WGSL shader wrapper, `crates/ui/src/shader.rs:1`).

- **Registry:** `pub struct Sonora { pub session: Entity<Session>, … }`, `impl Global for Sonora`
  (`crates/state/src/lib.rs:302-362`). Access: `Sonora::global(cx).playback.clone()`.
- **Events:** mutating entities are `EventEmitter<E>`; producers `cx.emit`, consumers
  `cx.subscribe(&e, …).detach()` at construction time.
- **Observation:** `cx.observe(&e, …)` for change-notified reads (`Playback` observes `queue`,
  `playback.rs:521-528`; `Root` observes `session` to clear screens on sign-out, `root.rs:263-282`).
- **Mutations:** `entity.update(cx, |this, cx| { …; cx.notify(); })`. **Views never mutate state
  directly** — they call methods on state entities (`Root::show` → `detail.update(|d|
  d.open_album(&id, cx))`, `views/src/root.rs:1218-1229`).
- **Screen-level state:** each screen has a paired state entity (`HomeView`↔`Home`,
  `SearchView`↔`Search`, …) constructed in `Root::new` (`root.rs:299-366`); multiple views can
  share one state entity (three `Search` entities: page, suggestions, powerbar).
- **Settings pipeline** (canonical example, `crates/state/src/settings.rs`):
  `set_system_theme()` (`:3200`) → `schedule_save()` → `cx.notify()` + **debounced** `save_quietly()`
  (`:3319-3343`, timer inside `cx.spawn`, task handle overwritten) → `save_now()` re-reads the
  file and **refuses to write if it changed on disk** (watcher + conflict detection, `:3414-3458`),
  atomic replace, single toast on persistent failure (`give_up`, `:3399-3410`).

### 2.3 Async orchestration

One shared multi-thread tokio runtime built in `Io::new` and stored as a GPUI global
(`crates/state/src/lib.rs:156-246`): **4 workers** ("network calls and the json they answer
with, never a long computation"), **8 blocking threads** ("where the sqlite reads, the artwork
disk cache and DNS lookups go"), 2 s linger; glibc `malloc_trim` after library work goes quiet
(`:254-265`).

**The canonical load pattern** (`crates/state/src/session.rs:866-883`):

```rust
self.libraries = None;
let io = self.io.clone();
self.libraries_task = Some(cx.spawn(async move |this, cx| {
    let read = join(io.spawn(async move { provider.libraries().await })).await;
    this.update(cx, |this, cx| {
        this.libraries = Some(read.map_err(|error| format!("{error:#}")));
        cx.notify();
    }).ok();
}));
cx.notify();
```

Properties (also codified in the core AGENTS.md rules):
1. Work runs **on tokio** (`io.spawn`), never on GPUI's background executor.
2. Results return through `Entity::update` on the UI thread, ending with `cx.notify()`.
3. The `Task` is **stored in a field** so a new load cancels the old by dropping it — GPUI tasks
   are cancelled on drop. "Never detach a data load."
4. Helper `Io::load(work, apply, cx)` wraps the pattern generically (`state/src/lib.rs:220-231`).
5. Blocking work uses `io.spawn_blocking` (library snapshot writes, `library.rs:1507-1541`).
6. **Cancellation-by-generation:** `Playback` keeps `starts`/`seeks`/`ends` counters so stale
   background results can detect "the listener moved on" (`playback.rs:444-446`).
7. **Connectivity as state:** every load failure routes through `state::blamed/noted/settled`
   (`lib.rs:278-300`) into the `Network` entity — one screen's failure puts the whole app
   offline rather than only its page; `Network` probes and emits `Reconnected`, which screens
   subscribe to in order to reload (`root.rs:294-297`). Errors are flattened into `String`
   reasons for the page's error state.
8. **User-facing errors:** `Toasts` (`crates/state/src/toast.rs`) — severity `Outcome`
   (Plain/Done/Info/Warning/Failed/Loading), Fluent key + optional detail, `ToastAction` buttons
   that can navigate to a target or open a URL.

### 2.4 Navigation & routing

Deliberately tiny: `crates/router` is **517 lines total** (`navigation.rs` 112 lines).

- **Destinations are a flat enum** — `Destination { Home, History, Releases, Library(LibraryTab),
  Album(SharedString), Song(SharedString), Playlist, Folder, Artist, User, Genre, Picks, Shelf,
  Radio, Search, Settings(SettingsPage), Equalizer, Fullscreen, Customize }`
  (`router/src/lib.rs:386-414`); IDs are `SharedString` parsed at the boundary.
- **History:** `Navigation { trail: Vec<Destination>, at: usize, last_settings }`
  (`router/src/navigation.rs:9-16`). `go()` truncates forward history and pushes; `back()/forward()`
  move `at`; `replace()` swaps the current entry so Back never revisits stale pages;
  `up(parent)` = drill-in return with loop avoidance (`:77-86`); a `Fullscreen` destination is
  **replaced, not stacked**, so exiting fullscreen never backs into it (`:44-52`).
- **API:** free functions over a global — `router::init/navigate/replace/back/forward/up/open_settings`
  + `router::trail(cx) -> Entity<Navigation>` (`lib.rs:482-517`).
- **Consumption:** `Navigation` is `EventEmitter<NavigationEvent>`; `Root` subscribes
  (`root.rs:288-292`) and runs `show(destination)` (`root.rs:1150-1300`) which clears listings,
  swaps shell (`Workspace` vs `Fullscreen`), tells every screen entity whether it is visible,
  builds/reuses the destination's `AnyView`, hands the screen's `Toolbar` to the chrome, and
  calls `workspace.set_content(content, header, cached, cx)` (`shells/workspace.rs:202`).
- **Views are cached, not recreated:** `Screens` (`root.rs:66-96`) holds long-lived
  `Option<Entity<…>>` per detail screen; navigating to an album reuses `self.album(cx)` and just
  calls `detail.open_album(id)` — **this is how per-page state survives going back.**
- **Deep linking:** URLs/files/CLI hand-offs → `follow()` → `Opened` event →
  `destination(&Linked) -> Option<Destination>` → `router::navigate` (`main.rs:238-351`).

### 2.5 Persistence

Four stores, each with a distinct job:

| Store | Job | Source |
|---|---|---|
| `state.sqlite` | Authoritative app data: `app_state` (kv), `plays` history, flags, playlists, favorites, downloads, scrobble backlog | `sonora-core/crates/storage/src/lib.rs:22-131` |
| `cache.sqlite` | Reconstructible data: `snapshots`, local-file scan index, lyrics. Writes are **last-load-wins** (`write_newer` compares `started_at` vs stored `saved_at`) so a slow old answer never overwrites a newer one | `storage/src/cache.rs:39-140` |
| `settings.toml` | Deliberate user preferences only — *"Everything the app changes on its own while running … goes in state.sqlite … so a sidebar drag never rewrites the preferences file"* (`settings.rs:1-6`). Watched with `notify`, hot-reloaded, conflict-safe atomic replace | `crates/state/src/settings.rs` |
| `archive` snapshots | Library pages kept for next launch (`Library::keep` → `io.spawn_blocking` → `snapshots.keep`) | `state/library.rs:1486-1530` |

Connection management (`storage/src/lib.rs:133-316`): pooled connections (pool capped at 4 idle),
WAL with graceful fallback, `synchronous=NORMAL`, `journal_size_limit=16MiB`, `temp_store=MEMORY`,
`cache_size=-8MiB`, `busy_timeout=5s`. **Migrations are "apply-if-missing schema + ad-hoc
fixups", not a versioned framework** (e.g. `cache.rs:229-243` detects a missing column, adds it,
drops rows for rescan). Cross-app compat is maintained by convention.

### 2.6 Error handling

- `anyhow::Result` at boundaries with lowercase `.context("cannot …")`; inside state entities,
  errors are flattened into `String` reasons (`format!("{error:#}")`) stored on the entity for
  page error states.
- Central `Network` connectivity entity (see 2.3.7).
- `Toasts` for user-facing failures with actions/undo.
- No `unwrap()` in production paths; panic hook installed by `logging::init()`.

---

## 3. UI system

All reusable components live in **`crates/ui/src/`** (one file per component, exported via
`ui/src/lib.rs:1-181`). App chrome and screens live in `crates/views/src/`
(`shells/` workspace+fullscreen, `chrome/` title bar/sidebars/player bar/toasts/toolbar,
`screens/` home/library/detail/search/settings, `shared/` page furniture).
**`crates/ui` knows nothing of music** — it depends only on gpui/i18n/icons.

### 3.1 Component inventory (verbatim report, verified spot-checks)

| Component | Module | Notable symbols | Reusable for AniList? |
|---|---|---|---|
| Button | `button.rs` | `Button`, `Variant` (Ghost/Secondary/Outline/Primary/Destructive), `Shape`, `Palette`, `SMALL_INSET`, `pressing()` | Yes |
| Card | `card.rs` | `Card`, `CARD_GROUP` (cover + label + play affordance) | Yes (image-tile driven) |
| Input | `input/mod.rs`, `input/element.rs` | `Input`, `single_line`, `INPUT_CONTEXT`, `FieldMarks` (caret, selection, IME, clearable) | Yes |
| Form | `form.rs` | `Form`, `Field`, `FORM_CONTEXT`, `Submit`, `NextField`, `PreviousField`, `step_focus` | Yes |
| Menu / context menu | `menu.rs` | `Menu`, `MenuItem`, `MenuSearch`, `SubmenuState`, `MENU_CONTEXT`, `MenuPress` (searchable menus!) | Yes |
| Popup | `popup.rs` | `Popup::new(at, menu)`, `above()`, `sticky()`, `on_close()` | Yes |
| Popover / Dropdown / Picker | `popover.rs`, `dropdown.rs`, `picker.rs` | `Popover`, `Popovers`, `Dropdown`, `Picker` | Yes |
| Modal | `modal.rs` | `Modal`, `ModalFocus`, `EscapeGuard`, `corners()` | Yes |
| Toast / Notice | `toast.rs`, `notice.rs` | `Toast`, `Notice` | Yes |
| Tooltip | `tooltip.rs` | `Tooltip`, `Tipped`, `Perch`, `ClippedText`, `DELAY` (800 ms) | Yes |
| Table | `table/mod.rs`, `table/layout.rs` | `Table`, `TableDelegate`, `TableSource`, `TableState`, `Cell`, `Listing` trait, `TABLE_CONTEXT` (virtualized, sortable, keyboard selection, drag-reorder, skeleton rows) | Yes |
| Deck | `deck.rs` | `Deck::new(...).rows(...).gap(...).draw(...)` (windowed row virtualizer with prefetch) | Yes |
| Scroller / Scrollbar / Glide | `scroller.rs`, `scrollbar.rs`, `glide.rs` | `Scroller`, `Scrollbar`, `Glide`, `perch_room`, `return_top`, `MiddleScroll` | Yes |
| Tabs | `tabs.rs` | `TabBar`, `Tabs` | Yes |
| Checkbox / Switch / Radio | `checkbox.rs`, `switch.rs`, `radio.rs` | `Checkbox`, `Switch`, `Radio` | Yes |
| Label / Badge / Separator / Hint / Kbd | `label.rs`, `badge.rs`, `separator.rs`, `hint.rs`, `kbd.rs` | `Label` (`.eyebrow()`), `Faint`, `Badge`, `Kbd` | Yes |
| Skeleton / Spinner / Vacancy / Shield | `skeleton.rs`, `spinner.rs`, `vacancy.rs`, `shield.rs` | `Skeleton`, `Initials`, `Spinner`, `Vacancy`, `Shield` (empty states, scrim/hit-blocker) | Yes |
| Artwork / Avatar / palette | `artwork.rs`, `palette.rs` | `Artwork`, `Avatar`, `Prefetch`, `PREFETCH_REACH`, `CoverPalette` | Mostly (image loading + color extraction — images will be posters/banners here) |
| Panel | `panel.rs` | `Panel`, `Side`, `grip()` (resizable side panel with snap grip) | Yes |
| Drag & pin | `drag.rs`, `pin.rs` | `Edge`, `Ghost`, `drop_gap`, `drop_into`, `drop_marker`, `Pin`, `Pinnable`, `Spot` | Yes (mechanism; `PinKind` values are music-specific) |
| Glass / Veil / Wallpaper | `glass.rs`, `veil.rs`, `wallpaper.rs` | `Glass`, `blurring()`, `popover_fill()`, `VeilEdge`, `VeilRamp` | Yes |
| Linger | `linger.rs` | `Linger`, `lingers`, `Leave::{Fade,Recede}` — exit animations for elements that leave the tree | Yes |
| Window controls | `controls.rs`, `traffic_light_controls.rs` | `WindowControls`, `WindowFrame`, `Control` (custom frame, Linux) | Yes |
| Filters | `filters.rs` | `Filter`, `RangeScrubber`, `SortAxis` | Yes |
| **Music-specific** | `views/src/shared/transport.rs`, `visualizer.rs`, `waves.rs`, `level_meter.rs`, `response_graph.rs`/`response_sketch.rs`, `flight.rs`, `sparkle.rs`, `qr.rs`, `otp.rs` | `Scrubber`, `Visualizer`, `Levels`, `ResponseGraph`, `Flight`, `Zoom` | No |

### 3.2 Composition patterns

- **Builder/consuming setters:** every component is a plain struct with `#[derive(IntoElement)]`,
  a `#[track_caller] new(id: impl Into<ElementId>)` (element id = identity *and* keyed-state key),
  chainable consuming setters returning `Self` — `Button::new("id").icon(..).label(..).primary().small()`
  (`button.rs:152-472`).
- **Component = wrapper around a `Stateful<Div>`:** components implement
  `Styled`/`InteractiveElement`/`StatefulInteractiveElement`/`ParentElement` by delegating to the
  inner div (`button.rs:474-501`), so callers use GPUI's fluent tailwind-like API.
- **`render()` idiom:** `RenderOnce::render` destructures `let Self {..} = self`, composes with
  `.when(cond, |this| ..)`, `.when_some(opt, ..)`, `.map(..)`, ends by re-applying caller style
  overrides captured at the start (`std::mem::take(base.style())` … `.refine(&overrides)`,
  `button.rs:716,1115`). Paint-order tricks are done by re-styling after handlers are attached
  (`button.rs:1116-1129`).
- **Per-element cross-frame state:** `window.use_keyed_state(key, cx, init)` keyed by stable
  `ElementId` (incl. `ElementId::NamedChild(id, "glow")` subkeys) — button shape memory
  (`button.rs:555-572`), `Glow::keyed` (`motion.rs:526-529`), modal `EscapeGuard` (`modal.rs:311-319`).
- **Screens are `Render` entities:** `cx.new(SidebarLeft::new)`, `cx.observe`, passed as
  `Entity<T>`/`AnyView`. `Workspace` holds `content: AnyView` + optional `header: AnyView`
  (`shells/workspace.rs:200-213`); a `Shell` trait abstracts `title_bar()`/`footing()`.
- **Traceable flows (definition → usage):**
  - Button hover: token `theme.secondary_hover` (`theme.rs:381-382`) → `Button::render` palette
    (`button.rs:591-625`) → hover fill extracted (`button.rs:696-700`) → `Glow::keyed` +
    `on_hover` → `glow_fill(rest, fill, level)` (`motion.rs:595-603`) → `.bg(color)` +
    optional `backdrop_blur` (`button.rs:1116-1129`).
  - Sidebar slide: `SidebarLeft::toggle` bumps `resize.slides` (`chrome/sidebar_left.rs:230-245`)
    → `Workspace::render` reads `occupied_width()`/`slides()` and steps `Slide::follow` spring
    (`shells/workspace.rs:285-297`) → cached-at-full-breadth sidebar inside clipping wrapper
    `slid()` (`workspace.rs:653-684`) → drag snaps across midpoints (`chrome/mod.rs:216-231`).
  - Modal open: `Modal` → `Linger` wraps scrim (fade-out) + panel (`.rising("modal-rise")`)
    (`modal.rs:355-371,505`) → `Rising` = GPUI `Animation::new(entrance_span()).with_easing(ease_out_expo)`
    (`motion.rs:265-271`) → `ModalFocus::enter` saves/restores focus (`modal.rs:62-74`).

### 3.3 Design tokens — four centralized homes

1. **Color tokens:** `Theme` struct (`crates/ui/src/theme.rs:369-432`) — ~35 named `Hsla` fields
   (`background, foreground, border, muted, overlay, secondary(_hover/_active), primary(_foreground/_hover),
   danger(_foreground/_hover), popover(_foreground), selection, sidebar(_accent/_border), title_bar_border,
   table_head(_foreground), table_row_border, table_hover, table_active(_border), status_error/success/warning/info`)
   + `radius`, `font_size`, `metrics`, `opacity`, `transparent`, `blur`, `tint`. Concrete values in
   `Theme::dark()`/`light()` (`theme.rs:444-538`): dark `background: #0b0b0b`, `radius: px(6)`, `font_size: px(14)`.
2. **Metric/size tokens:** `crates/ui/src/metrics.rs` — `Metrics` (`:110-173`): `pad: px(8)`,
   `inset: px(24)`, `control: 32`, `control_small: 26`, `field: 36`, `title_bar: 36`, `player_bar: 76`,
   `list_row: 52`, `thumb: 34`, `cover: 140`, `page: 1280`; row heights scale with font
   (`zoom()`/`roomy()`). `Rounding`: Square 0 / Subtle 6 / Rounded 10 / Round 20 px (`:54-62`).
   `Text` size ratios 0.77–2.15 of base (`:177-202`). Global scale 0.5–2.0 step 0.1. Device-pixel
   snapping `snapped()` and concentric radius `tucked()`.
3. **Motion tokens:** `crates/ui/src/motion.rs:16-41` — `CONTROL=110ms, QUICK=120ms, BASE=200ms,
   SLOW=320ms`, `DIM=100ms` (hover fade-out), `PRESS_SCALE=0.96`, `PRESS_SCALE_CARD=0.975`,
   `PRESS_REACH=120px`, entrance = BASE+50ms. `Springs` preset table (`:47-88`); user `Pace`
   multiplier (Slow 1.6× / Base / Quick 0.6×) + `Stillness` (reduce motion).
4. **Glass/material tokens:** `crates/ui/src/glass.rs:9-21` — `GLASS_FILL=0.2`, `GLASS_BLUR=8px`,
   `POPOVER_FILL=0.82`, `BAR_FILL=0.7`, `BAR_BLUR=18px`, `BAR_SATURATION=1.8`.

Tokens flow through `Theme::for_look(look, overrides)` (`theme.rs:878-905`): `Look` (user
appearance) + theme-file overrides (`assets/themes/`) → `Theme` global.

### 3.4 Theme system

- `Theme` implements GPUI `Global`; `ActiveTheme` trait extends `App` (`theme.rs:1018-1026`);
  every component reads `cx.theme()`. `Themed` wrapper (`themed.rs`) draws a subtree in a
  different theme.
- `ThemeKind::{System,Dark,Light}` (`theme.rs:148-152`); System resolves via
  `cx.window_appearance()` plus an atomic override (`:183-221`).
- `Look` (`theme.rs:129-143`) is the user-facing appearance: kind, rounding, font size, row size,
  transparency, blur, adaptive `tint`/`tint_secondary`.
- **Adaptive tinting:** `Theme::tinted(tint)` washes surfaces/borders/text at fixed strengths
  (`SURFACE_TINT 0.5`, `BORDER_TINT 0.4`, `TEXT_TINT 0.12`, `theme.rs:28-33,547-610`), clamps
  accent saturation 0.6–0.85, and runs `readable_muted()` — an **iterative WCAG-contrast lift
  (≥4.5) of secondary text over every surface/fill** (`theme.rs:612-644`).
- **Theme switching animates:** `Theme::fade` crossfades *palettes* (mixes all ~35 colors per
  frame over 320 ms, ease-out cubic, stepped at ≤60 fps via a background timer, `theme.rs:22-26,921-950`).
- **Transparency/window see-through:** `see_through()` thins every fill with floors/weights
  (`SURFACE_FLOOR 0.2`, `HEADER_WEIGHT 0.5`, `theme.rs:54-73,849-876`); `backdrop()` maps settings
  to `WindowBackgroundAppearance::{Blurred,Opaque,Transparent}` (`:102-110`); `WindowBlur` global
  tracks platform blur support live (`:78-96`).
- **Cover-driven colors** (`cover_fill()`/`primary_of()`, `theme.rs:650-717`): derives control
  fills from artwork palette with pinned saturation/lightness. The *mechanism* is transferable as
  "content-driven accent" (e.g. tint the UI with the currently-viewed anime's dominant color).

### 3.5 Typography, spacing, icons

- **Fonts** embedded via build script (`crates/sonora/src/assets.rs:6,44-51`): Inter
  (Regular/Medium/SemiBold/Bold/Italic) + Persian + Hangul; loaded with
  `cx.text_system().add_fonts(embedded)` at startup (`main.rs:140`). Window `rem_size` =
  `theme.font_size`, so tailwind `rem` classes scale with the text setting; separate interface
  zoom via `window.set_zoom`.
- **Type hierarchy:** single `Text` enum of ratios (`metrics.rs:177-202`) resolved via
  `theme.text(step)` (`theme.rs:907-909`); weights set ad hoc (`FontWeight::MEDIUM` for large
  buttons); line-height `LEADING 1.25`.
- **Spacing:** `metrics.pad` (8) tight gaps, `metrics.inset` (24) page gutters; component-local
  constants derive from metrics (Button `INSET 12`, `GAP 6`, `LARGE_INSET 16` — `button.rs:30-36`).
  Page max width `metrics.page = 1280` with `PageWidth::Centered/Wide` (`chrome/mod.rs:256-268`).
- **Icons:** `crates/icons/` — build-script-embedded SVG **packs** over a Lucide base (`BASE="lucide"`,
  plus `iconoir`, `remix`, `solar`, and a `common` override pack — `assets/icons/`). Runtime
  resolution with fallback chain pack→common→lucide, warning on miss (`icons/src/lib.rs:79-137`).
  Referenced by string path: `icons::path("icons/x.svg")` → `svg().path(..).size(..).text_color(..)`
  (tinted via `text_color`/currentColor). Active pack switchable at runtime (`icons::set`);
  `Assets` implements GPUI `AssetSource` (`:93-107`).

### 3.6 Animation system

**Primitives:**
1. `Animation`/`AnimationElement` via `.with_animation(id, animation, |el, delta| ..)` for
   one-shot entrances; `Motioned::motion` wraps `Motion::animation()` = duration +
   `ease_in_out`/`ease_out_quint` (`motion.rs:105-123,405-423`).
2. **Hand-driven frame loops** for interactive motion: state in `use_keyed_state`,
   `window.request_animation_frame()` while running, stepped each render. Types: `Sprung`
   (spring stepper over GPUI `SpringState`, `motion.rs:900-979`), `HoverFade` (`:449-508`),
   `Glow` (`:514-591`), `Entrance` (`:186-217`), `Cascade`/`Unfold` (`unfold.rs`), `Movement`
   (`:993-1023`).
3. `spring(duration_secs, bounce)` → `SpringConfig` (`:92-95`); `Sprung::follow` clamps stalled
   frames to `STEP_STALL=64ms`, lands within per-site epsilon, lands instantly under reduced
   motion (`:955-978`).
4. **Async timers** outside render: theme fade (`theme.rs:929-949`), transition cleanup
   (`root.rs:1005-1035`), submenu close delay (`menu.rs:160-185`), shared 120 Hz tick to coalesce
   slower redraws (`views/src/shared/animation.rs`).

**Per mechanism:**

- **View/screen transitions:** `Entrance` (250 ms, manual `ease_out_expo`) applied as
  `.veiled(hidden)` (scale `1 − 0.01·hidden` + blur `1.5px·hidden`, **opacity left alone**) or
  `.entering(hidden)` (adds opacity) (`motion.rs:225-243`). The workspace draws a **scrim of the
  page's own background color** at `hidden` opacity instead of fading the cached page, and only
  pays the uncached opacity path on transparent windows (`workspace.rs:441-479`, long rationale
  comments). Trigger: `Workspace::reveal_content` → `cx.notify` + cleanup task after
  `entrance.span()` (`workspace.rs:215-246`).
- **Hover/focus:** `Glow` = instant on, eased fade-out over `dim_span()` (100 ms, `ease_out_quad`)
  (`motion.rs:566-591`); `HoverFade` = eased both ways, reversing mid-fade from current position
  (`:449-508`). Hover listeners registered with `HoverListenerMode::InputModalityIndependent` so
  keyboard focus lights rows identically. Focus rings via GPUI; focused-row text via
  `Glowing::glow_text` (`table/mod.rs:2239`).
- **Press:** `Pressing::pressing` (`motion.rs:717-811`) — `layer_scale` toward `PRESS_SCALE`,
  spring `Springs::PRESS` (0.1 s) down / `Springs::RELEASE` (0.25 s, bounce 0.15) up; a click
  shorter than the press still shows it (`PRESS_LANDED=0.85`); cancels on drag/pointer-exit/
  window deactivation; wide controls shrink by the same pixel distance (`sized_depth`,
  `PRESS_REACH`).
- **Sidebar:** two coordinated systems. (1) *Fold* — content switches Full⇄Compact at
  `(rail_width+MIN_WIDTH)/2` with crossfade from actual width (`sidebar_left.rs:862-869`).
  (2) *Slide* — `SidebarResize.slides` counter (bumped on toggle and on drag snapping,
  `chrome/mod.rs:216-241`) drives `Slide::follow` in the workspace: `Sprung` on
  `spring(paced(200ms), 0)` (`workspace.rs:24-89,709-713`); reversal mid-flight keeps velocity.
  Panel rendered **cached** at full breadth inside a clipping wrapper (`slid()`,
  `workspace.rs:653-684`); cramped windows switch to an overlay sliding `left(overlay_width)`
  with a Shield dismissing on click (`sidebar_left.rs:997-1019`).
- **Modal:** entrance `Rising` (`Animation` + `ease_out_expo`: opacity, zoom, blur); exit via
  **`Linger`** — the element is dropped and the lingering host repaints the last frame while it
  fades/recedes (`Leave::Recede` for the panel, `Leave::Fade` for the scrim) (`linger.rs:1-60`,
  `modal.rs:355-371,505`). Dismiss: outside click on Shield scrim, close button, Escape
  (topmost-only `EscapeGuard` via `cx.intercept_keystrokes`, yielding to open menus,
  `modal.rs:131-166`), or `Dismiss` in `FORM_CONTEXT`.
- **Content appearance (lists):** `Cascade` staggered row surfacing — 220 ms each, 18 ms stagger,
  rises 12 px out of 10 px blur, `ease_out_cubic`, keyed per row so only *new* rows animate
  (`unfold.rs:12-96`); `Unfold` springs container height to content (spring 0.22 s, bounce 0.04,
  measured one frame behind via canvas probe, `unfold.rs:101-165`); `Skeleton` placeholders while
  tables load.
- **Window effects:** `TitlebarOptions { appears_transparent: true, traffic_light_position,
  app_owns_titlebar_drag: true }`, `window_background: backdrop(...)`,
  `frame_interval`/`inactive_frame_interval` (battery), Linux `window_decorations` + custom
  `WindowFrame`/`WindowControls`, `window_radius` clamped to half title-bar height
  (`main.rs:511-650`, `chrome/mod.rs:80-95`); `foot_fade` — blur veil + 8-piece gradient haze
  band under floating chrome (`chrome/mod.rs:131-197`, `HAZE_PIECES=8`).
- **Performance discipline (documented in code):** backdrop blur is "the priciest thing the
  renderer does per frame" — gated behind `blurring(cx)` with flat-fill fallbacks (`glass.rs:23-29`);
  blur fades by *opacity of the blurred copy*, never by blur width (`glass.rs:96-97`);
  `view.cached(style)` with explicit rules for when caching must be dropped (opacity bakes into
  primitives, `workspace.rs:443-479`); `request_animation_frame` only while a motion runs; theme
  fade stepped at display rate; global reduce-motion honored everywhere (`Stillness`,
  `motion.rs:360-403,1027-1097`).

### 3.7 Interaction

- **Keyboard shortcuts** (`crates/input/src/lib.rs`, `shortcuts.rs`): actions declared with GPUI
  `actions!` (~60, `lib.rs:18-63`). A static `SHORTCUTS` table (`shortcuts.rs:139-419`) gives each
  action: id, Fluent description key, settings `Section`, `Scope` (`Anywhere`/`AwayFromText`/
  `Browsing`), per-platform defaults, bind fn. `bindings()` emits GPUI `KeyBinding`s with context
  predicates like `"Workspace && !Input"`; **plain (unmodified) keys are always scoped away from
  text so typing never breaks** (`shortcuts.rs:127-137`). Contexts: `Workspace, Input, Menu, Form,
  Table, Search, Powerbar, Filter, Checklist, CoverViewer` (`lib.rs:44-56`). **Full user-rebind
  UI**: overrides in settings.toml with key-stealing dedupe (`shortcuts.rs:475-538`).
- **Dispatch:** GPUI context-stack matching; `.key_context(ctx).track_focus(&focus).on_action(cx.listener(..))`.
  Workspace installs listing-level fallbacks (`on_listing_focus` focuses the visible table then
  runs the action, `workspace.rs:483-503,686-707`). Table binds its own arrows/PageUp/Down/
  Home/End/Enter/Remove in `TABLE_CONTEXT` (`table/mod.rs:3140-3165`).
- **Navigation keys:** `NavigateBack/Forward` on `alt-left`/`back`/`cmd-[` (`shortcuts.rs:221-237`);
  two-finger touchpad swipe steps history (`crates/ui/src/swipe.rs` + `chrome/swipe_cue.rs`,
  `REACH=150px`, drift guard 30 px).
- **Context menus:** right-click sets `context_menu: Option<(target, Point)>` → `Popup::new(position,
  menu).on_close(listener)` (`sidebar_left.rs:158-166`). Menus support icons, checkmarks,
  separators, submenus with 160 ms delayed close + hover-corridor tracking (`SubmenuState`,
  `menu.rs:34-185`), and **searchable menus** (`MenuSearch` steals focus, restores on close,
  `menu.rs:267-373`). Escape closes menus first, then the topmost modal.
- **Search:** `views/src/screens/search.rs` — `Input` observed; every text change calls
  `suggestions.ask(&query, cx)`; suggestions render in an `Unfold` box with `Cascade` rows,
  keyboard pick-walk with a stable picked key, Escape dismisses, submit opens results, emptying
  reverts to browsing (`search.rs:185-230`). In-page filter via `/` (`OpenFilter`,
  `chrome/toolbar.rs`). *(No UI-side debounce — throttling lives in the state layer.)*
- **Focus:** per-view `FocusHandle`s, `track_focus`, `focus_after_frame` (avoids double-focused
  a11y nodes), `ModalFocus` saves `window.focused()` and restores on close (`modal.rs:47-120`),
  `FocusFallback` for menus whose owner disappears (`menu.rs:326-330`), root queues pending focus
  per destination (`root.rs:174-214,1438-1446`). Tab-cycling is GPUI-native (no custom code found).
- **Scrolling:** `Scroller` (fade bands `fade_scrolled/fade_remaining/fade_bottom`, `hold()`
  anchor-preserving reflow, `keep()` pinning) + `Scrollbar` entity (inset/passive/edge variants)
  + `Glide` shared smooth-scroll controller (spring- or ease-stepped offset, lost-frame watchdog,
  `mark_scrolling` to suppress hover churn) + middle-click autoscroll (`table/mod.rs:3229-3235`)
  + floating "back to top" (`perch_room`, `return_top`). Touch momentum/overscroll is
  platform-native.

---

## 4. Engineering practices

- **Module organization:** one lowercase file per job; private `mod` declarations in `lib.rs`
  with a `pub use` block as the public surface (`state/src/lib.rs:1-143`, `ui/src/lib.rs:1-181`);
  `mod.rs` for directories.
- **`AGENTS.md` as the engineering handbook** in both repos: dependency direction, token rules,
  Fluent rules, a11y rules (every interactive element carries `role`/`aria_*`;
  `debug_assert` for unnamed buttons — `button.rs:819-822`), test rules, Conventional Commits,
  cross-repo workflow (`scripts/with-core.sh`).
- **Comments explain *why*, not *what*** — nearly every const carries its rationale. This is
  exceptional and worth emulating.
- **Naming/idioms:** `const`s before types; types answer questions about themselves
  (`Origin::shelf`, `Subject::is_song`); extension traits for cross-crate behavior
  (`table.play(row)`); two-arm booleans as `match`; let-else early return; log messages prefixed
  by subsystem (`"playback: …"`) in English only.
- **Logging:** `log` + `env_logger`, console (warn) + rotating 16 MiB disk file (debug,
  per-subsystem filter), panic hook, `Redacted` wrapper scrubbing secrets. **No tracing, no spans.**
- **Testing:** 301 `#[test]` functions across 64 `mod tests` blocks; unit tests at the bottom of
  the file they cover (even `main.rs:897-911`); the only integration-test dir is
  `crates/ui/tests/a11y_tree.rs` — accessibility-tree regression tests for every UI primitive.
  Philosophy: *"A test earns its place when it pins down a rule, a parser, a tricky edge case or
  a bug that could come back."*
- **Clippy:** workspace `[workspace.lints.clippy]` with ~13 warn lints (redundant_clone,
  or_fun_call, large_types_passed_by_value, large_stack_frames…); clean `--all-targets`.
- **Generated files** (`scripts/`): icons, third-party notices, README translation table,
  font subsetting — regenerated, never edited.
- **Doc prose:** minimal `docs/`; knowledge lives in `AGENTS.md`, `README.md`, `CHANGELOG.md`
  (Keep-a-Changelog, ~10-word entries) and doc comments.

---

## 5. Reusable patterns (carry to the AniList client)

1. **The whole `crates/ui` design system minus music widgets** — especially `theme.rs` (tokens +
   WCAG-contrast adaptive tinting), `metrics.rs`, `motion.rs` (`Sprung`, `Glow`, `HoverFade`,
   `Springs`, `Entrance`, reduce-motion), `button.rs`, `input/`, `menu.rs`, `modal.rs`,
   `tooltip.rs`, `table/`, `deck.rs`, `scroller.rs`/`glide.rs`, `form.rs`, `toast.rs`,
   `vacancy.rs`, `skeleton.rs`.
2. **`Linger` exit-animation host** — solves "element left the tree, can't animate out".
3. **Icons pack architecture** — Lucide base + themed packs + `common` overrides, build-script
   embed, string-path refs.
4. **Shortcut architecture** — static table + scopes as context predicates + user rebinds with
   dedupe; plain keys always scoped away from text inputs.
5. **Sidebar pattern** — slides counter + `Sprung` spring in the shell + cached-clipped panel +
   fold-threshold crossfade + rail/overlay adaptive modes.
6. **Page transition pattern** — Entrance veil + background-color scrim (cache-preserving) +
   cleanup task.
7. **Router** — flat `Destination` enum + tiny history entity + free-function API + cached views
   per screen (state survives back navigation).
8. **`Io` runtime wrapper + canonical load pattern** — `io.spawn` → `this.update` → `cx.notify`,
   stored tasks for cancellation, `Io::load` helper.
9. **`Network` connectivity entity** — one global online/offline state instead of per-page errors.
10. **Dual-store persistence split** — `settings.toml` (deliberate) vs `state.sqlite` (runtime,
    debounced) vs `cache.sqlite` (reconstructible, last-load-wins).
11. **Custom `HttpClient` over reqwest with disk cache + request coalescing** (`Flight`) —
    directly reusable for GraphQL + image traffic.
12. **`Panel` resize grip, drag/pin mechanism, `Themed`, `snapped()`/`tucked()`, Fluent `t!`
    wrapper, a11y discipline, `AGENTS.md`-as-handbook, clippy config, dev-profile opt-level=2 for
    ui/views.**

## 6. Patterns unsuitable for AniList (music-specific — do not carry over)

- **Playback stack:** `sound`, `engine` (decoders, equalizer, analysers, loudness normalisation),
  rodio/cpal/symphonia forks, real-time `[profile.dev]` opt-level overrides.
- **Provider system:** nine streaming providers + local files, OAuth/cookie webview sign-ins,
  DRM/Widevine CDM host re-exec, YouTube PO-token minting, anti-bot challenges, offline/downloads
  subsystem.
- **Music domain state:** `Queue`, smart shuffle, radio stations, Jam/Soloist, scrobble backlog,
  lyrics (LRC/TTML + karaoke), Discord Rich Presence / MPRIS / SMTC remote bridges, listening
  sessions (`rooms`), equalizer, waveform visualizer, mini player, transport bar/scrubber,
  cover-flight animation (`Flight`).
- **Library scanning:** local-file scan index, folder watchers, musicbrainz cover lookup.
- **Plays-history tables** (`plays`, `forgotten_plays`, horizons) — track-play specific; the
  AniList analog (watch/read progress) has a different shape.
- **Music shortcut semantics** (space = playback, arrows = volume/seek, `q` queue, `l` lyrics).
- **`PinKind::{Song,Album,Artist,Playlist,Radio}` values** — mechanism transfers, values don't.
- **Cover-art-driven accenting** (`CoverPalette`) — the mechanism transfers as content-driven
  accent; the semantic (album art) maps to posters/banners.

## 7. Recommended AniList architecture

Mapping Sonora's structure onto the AGENTS.md brief for this project:

| Sonora element | AniList equivalent |
|---|---|
| `sonora-core` (git-pinned, GPUI-free) | **`anilist` domain**: GraphQL client, models, API operations, domain abstractions — one GPUI-free layer. *(For a first build, a separate workspace crate rather than a separate repo is acceptable; the split can be extracted later once the boundaries stabilize.)* |
| `music` traits/models | `anilist` domain traits — the only thing `state`/`views` see |
| `logic` (pure decision rules) | AniList-specific rules: media-list status transitions, scoring, airing-schedule math, search ranking |
| `archive`/`storage` (rusqlite, WAL, pooled) | `storage`: SQLite persistence + caching (media cache, list state, image cache) |
| `state` crate (entities + `Io` + orchestration) | `state`: GPUI entities (Session/Library/Detail/…), shared tokio runtime, canonical load pattern |
| `views` (shells/chrome/screens/shared) | `views`: Workspace shell, chrome (title bar, sidebar, toolbar), screens (Home, Library, Media detail, Search, Settings) |
| `ui` crate (design system, no domain) | `ui`: same design system, `ui` must never know about AniList types |
| `router` (flat enum + history) | `router`: `Destination { Home, Media(SharedString), Library, Search, Settings(..), … }` |
| `input` (shortcut table + scopes) | `input`: same architecture |
| `i18n`, `icons`, `embed`, `cli`, `webview` | Same crates; `webview` reused for AniList OAuth sign-in |
| `http::Client` shim (cache + coalescing) | Reuse for GraphQL + CDN image traffic |

**Key architectural translations:**
- Playback controls → episode/chapter progress controls; music library → anime/manga library;
  artist pages → media detail pages; queue → planning/watch-progress.
- Media-detail state follows the `Detail` pattern: instant header from cache (`peek_album` →
  `peek_media`), then fetch, then `DetailEvent` — good for GraphQL latency.
- AniList OAuth replaces provider sign-ins; token storage follows the redaction/logging rules.
- Keep the four-store persistence split; media cache is `cache.sqlite`-shaped (reconstructible),
  user list edits are `state.sqlite`-shaped (authoritative), preferences are `settings.toml`-shaped.

---

## 8. Verification caveats and unresolved questions

**Verified in this study** (read directly): GPUI fork URL + rev (Cargo.toml:65-66 and Cargo.lock:2745-2747),
toolchain `1.100.0`, workspace `members = ["crates/*"]`, app-repo crate list, zero GPUI
dependencies in sonora-core, `Metrics` symbols/values, `Sonora` global registry, `Io` runtime
shape, `Navigation`/`Destination` structure, token/motion constants, component inventory.

**Unresolved / needs follow-up before implementation:**

1. **Sonora-core rev drift:** the app pins core rev `6b7ee9c5…`; my core clone was at `main`
   (`249532e`) one day ahead. Storage/logic findings should be re-verified against the exact
   pinned rev if we borrow their schema patterns.
2. **GPUI fork delta vs zed upstream** was not fully enumerated. The fork adds `gpui_platform`
   plus fixes; fork-only APIs Sonora relies on (`backdrop_tint`, `backdrop_saturate`,
   `intercept_keystrokes`, `use_keyed_state`, `HoverListenerMode`, `cached`, `island()`) exist
   only at fork rev `8639183…` — we must pin the same fork/rev or verify equivalents.
3. **MSRV** — nothing declared beyond the pinned toolchain; unverified on other versions.
4. **`state` crate internals partially sampled:** `settings.rs` (4,405 lines), `playback.rs`
   (4,579), `library.rs` (5,158) were only partially read; per-field persistence of `StateValues`
   and the full engine hand-off were not exhaustively traced (much of it is music-specific anyway).
5. **UI items not read in depth:** `layout.rs` `Room` breakpoint pixel semantics; `flight.rs`
   internals; `popover.rs`/`dropdown.rs`/`picker.rs` details; `drag.rs`/`pin.rs` full API;
   table column resize. APIs cited from exports/imports only.
6. **Search debounce:** UI fires per keystroke; throttling lives in `crates/state` — unverified
   at that level.
7. **Focus cycling (Tab order):** GPUI-native; no Sonora-side custom code found.
8. **Touch overscroll/momentum:** assumed platform-native (`TouchPhase` used in `swipe.rs`); no
   custom code found.
9. **Theme file JSON schema** (`assets/themes/*.json`): existence and embedding verified; schema
   not studied.
10. **CI workflow contents and hot-reload mechanism** (`--features hot-reload`, lives in the
    fork/`dx` tooling): not investigated.
11. **Decision needed from you:** single repo vs. two-repo split for the AniList client from day
    one. Sonora's split exists to share a core with an iOS app; if no mobile sibling is planned,
    a workspace-internal `anilist` crate with the same GPUI-free boundary gives the same
    discipline with less overhead.

---

*Analysis complete. No workspace code was created or modified; `docs/sonora-analysis.md` is the
only artifact produced. Awaiting approval before any implementation phase.*
