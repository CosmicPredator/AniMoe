# AniMoe — Implementation Roadmap

Status: **Design — awaiting approval.** Phase plan for building the architecture defined in
`docs/architecture.md` (crate structure, state ownership, navigation), `docs/data-model.md`,
`docs/api-design.md`, and `docs/database-schema.md`.

Ground rules (AGENTS.md): never implement the entire application in one pass; each phase ends
with `cargo fmt`, `cargo check`, relevant tests, `clippy --all-targets`, regression fixes, and a
docs update. No phase claims completion without verification.

---

## Pre-implementation homework (before Phase 0, non-blocking)

1. **AniList OAuth client ID** — register one for distribution; record the rate-limit tier.
   Verify current grant types (implicit vs `authorization_code`+PKCE) against live API docs.
   *(Amended Dec 2026, auth switch: the grant question is resolved — AniList supports the
   Authorization Code Grant and the app implements it; `CLIENT_ID` /
   `CLIENT_SECRET` are supplied **locally via `crates/app/src/credential.rs`** (copied from
   `credential.example.rs`, validated by `crates/app/build.rs`), so this
   homework item no longer blocks development. It remains open only for a
   distributed-production client registration; the fixed redirect
   `http://localhost:2013/callback` must be registered byte-for-byte in whatever AniList
   application is used.)*
2. **GPUI fork delta audit** — enumerate the `sonorahq/gpui` fork's divergence from zed upstream
   at rev `8639183…` (fork-only APIs are load-bearing: `use_keyed_state`, `intercept_keystrokes`,
   `cached`, `HoverListenerMode`, `island()`, `backdrop_tint/saturate`). Pin the identical fork
   rev + `gpui_platform` in the workspace; commit `Cargo.lock`.
3. **Design-system component survey** — walk each `crates/ui` component and grep its GPUI API
   usage against the fork (fork-only APIs get flagged for early verification).
4. **Decisions needed from the human architect** — the open-questions list in
   `docs/architecture.md` §15; items 1–4 (client id, webview, multi-account, offline ambition)
   gate Phase 1–5 scope.

---

## Phase 0 — Scaffold + design system

**Status: COMPLETED.** Verified evidence (workspace gate): `cargo check --workspace
--all-targets`, `cargo clippy --workspace --all-targets` and `cargo fmt --all -- --check` all
exit 0; 119 tests pass across the workspace (`ui` a11y_tree 40, `ui` lib 28, `input` 14,
`router` 8, `icons` 8, `i18n` coverage 5 + language 11 + translate suite, `views` showcase 3).
Headless dark/light frames captured to `/tmp/opencode/showcase-{dark,light}.png` and tall
below-the-fold frames to `showcase-tall-{dark,light}.png`, showing all 11 showcase sections
(swatch colors, typography, buttons, inputs, selection, cards, overlays, tabs, scroll,
empty states, motion); the sidebar carries 8+ destinations plus the sign-in row. Note: the
project develops **without new tests** from here on (per the Phase 0 review) — further phases
are verified by the workspace gate and headless/manual inspection, keeping the existing suites
green. (Clarified during the screens programme: this prohibits new *unit suites*; the per-group
headless verification harnesses are the sanctioned instrument. The startup-into-Showcase
behaviour described above was superseded by Group A — the app now opens on the session-driven
start destination.)

**Scope:** workspace manifest with pinned GPUI fork rev; build `ui` (minus music widgets:
scrubber, visualizer, waves, level meter, response graph, flight, qr, otp), `icons`, `i18n`,
`input` (empty shortcut table), `router` (Destination enum + Navigation history), `app`
bootstrap; Workspace shell + sidebar + title bar; theme/metrics/motion/glass tokens; dark/light
+ global scale; placeholder Vacancy destinations.

**Crates:** `app`, `ui`, `icons`, `i18n`, `input`, `router` (state stub).

**Depends on:** nothing.

**Acceptance criterion (verifiable):** window opens; sidebar navigates 8 placeholder pages;
back/forward/two-finger-swipe and `/` work; dark⇄light animates the 320 ms crossfade;
`cargo clippy --all-targets` clean; dependency-matrix CI lint green (`ui` has no domain deps).

## Phase 1 — Domain + auth vertical slice

**Scope:** `anilist` crate (GraphQL client over reqwest on the `Io` runtime, coalescing image
HTTP shim with 128 MiB disk cache, models + conversions with fixtures, OAuth browser flow with
loopback relay + manual-paste fallback, token keyring storage, rate limiter); `storage` (two-file
split, schema DDL, connection policy, migrations); `state` (Io, Session, Network, Toasts,
canonical load pattern); SignIn screen; session restore across restarts.

**Crates:** `anilist`, `storage`, `state`, `views`.

**Depends on:** Phase 0; AniList client id (homework 1).

**Acceptance criterion:** complete OAuth sign-in from a clean profile; Viewer query renders
name/avatar; sign-out clears screens and viewer cache rows; restart restores the session; with
network down, the connectivity strip shows and cached rows stay visible.

### Phase 1 — implementation record (integration pass, Dec 2026)

**Status: code complete; offline gate green; live sign-in pending verify-live items.**

What landed:

- `anilist` — `transport` (`Transport` trait + reqwest impl + `HttpRequest`/`HttpResponse`),
  `client` (pipeline: throttle acquire → send → status classify → envelope parse; partial-data
  success, query-only retries), `ops` + `queries` (media/list/user/activity/notifications with
  the verified spellings of api-design.md §11), `graph` wire types, `convert` + `models`,
  `auth` (fixed-redirect implicit flow + loopback relay + paste fallback — *superseded by the
  Group A authorization code grant switch below*), `token`
  (`SecretToken`, `TokenVault` over keyring + file), `throttle` (25/min token bucket),
  `cache` (`Cache` trait), `error` taxonomy — 57 tests (MockTransport fixtures, no network).
- `storage` — two-file SQLite layout (`cache.db` + `app_state.db`), pooled connections,
  schema/migrations, viewer cache tables, app-state kv + account rows, mutation queue —
  9 tests.
- `state` — `Io` runtime, `CacheBridge` (`Cache` over `storage::Database`), `Session` state
  machine (restore/browser/paste sign-in/sign-out/expiry watcher), `Network` connectivity
  entity, global registry — 9 tests.
- `app` — tracing logging (redacting writer over the global subscriber), rustls-first
  provider install + client wiring — 7 tests.

Gate evidence (this pass): `cargo fmt --all -- --check`, `cargo check --workspace
--all-targets`, `cargo test --workspace` and `cargo clippy --workspace --all-targets` all
exit 0; 201 tests pass across the workspace (0 failed). Dependency matrix re-verified at
depth 1: `anilist` no gpui/rusqlite/storage/state/views/ui; `storage` no
anilist/gpui/state/views/ui; `state` no direct reqwest/views/ui (reqwest arrives transitively
via `anilist`); `views` no anilist/storage/reqwest/tokio; `ui` no anilist/state/views/storage.
`Cargo.lock` still pins `gpui` + `gpui_platform` at the fork rev `863918372b0be02a…`.

Two lead-granted exceptions applied during integration:

1. Root `Cargo.toml`: removed the unused `app = { path = "crates/app" }` workspace-dependency
   entry (no crate depended on it; the `app` crate itself is unaffected as a member).
2. `anilist::token::TokenVault::set_preferred(kind)` added; `Session::restore` reads the
   `auth.storage` kv (written at sign-in, `keyring` | `file`) and seeds the vault with it, so
   the persisted backend choice is honored across runs instead of always starting on the
   keyring. Absent/unknown kv values default to keyring; the sign-in kv write is unchanged.

Open verify-live items (need one real signed-in session; plan §E.4): JWT claim names
(`exp`, `sub`), `customLists` wire semantics, whether the authorization echoes `state`,
`redirect_uri` omission acceptance by the live authorize endpoint, keyring runtime behavior
under the desktop Secret Service, and rate-limit restoration to the healthy tier.

## Application screens programme (user-ordered)

The user's own screen order — shell + navigation + sign-in, then Home, Discover, Search, detail,
profile, library, activity, settings — **supersedes the Phase 2–8 delivery order** for what gets
built next. The numbered phases above and below stay as the design record (scope, components,
acceptance thinking); the programme groups (A–I) re-sequence delivery around the user's list.
Each group lands behind the workspace gate, is verified with a headless screenshot harness, and
is recorded here with the plan template (Status / Landed / Gate / Deviations / Outstanding).

Clarifying the Phase 0 note on new tests: the project still creates **no new unit suites**; the
per-group headless verification harnesses (`crates/views/tests/<group>.rs`, state driven through
`state::testkit`) are the sanctioned verification instrument and are expected for each group.

### Group A — Shell, navigation, sign-in (user items 1–3)

**Status: complete** (offline gate; live-OAuth items outstanding, never claimed done).

**Landed:**

- Session-driven startup: `views::start_destination(cx)` resolves the opening destination
  (`Home` for a signed-in session, the sign-in gate otherwise); `app/src/main.rs` calls
  `router::init(views::start_destination(cx), cx)`.
- `Root` gate: a pure `target(destination, signed_in)` mapping decides the shown view —
  signed out, the gate catches every destination but the unlisted dev showcase; signed in,
  unfinished destinations show the honest placeholder (no action button). Session events wire
  the trail reset (`router::reset(SignIn)` on sign-out / auth-failure) and the
  AuthFailed/Expired/ExpiringSoon toasts; the sign-in destination shows the account arm as the
  post-auth interim (no navigation on `SignedIn` — the `replace(Home)` flip is Group B).
- `SignInView` renders all six `SessionState` arms from the live session (restore, idle gate,
  browser/paste authorizing with cancel, failed with retry, signed-in account) with the
  unconfigured-client-id notice and disabled browser button; `state::Session` gained
  `Authorizing(Authorization)`, `can_sign_in()`, `anilist::AuthFlow::configured()`.
- Shell chrome: `Workspace::set_bare` (no sidebar behind the gate), `TitleBarOptions::gated`
  (window controls + appearance toggle only), sidebar session-aware bottom rows (Profile,
  Settings, plus Sign out once signed in; Showcase and Sign-in rows removed), Escape→`Dismiss`
  on the gate context, and the unlisted `ctrl/cmd-alt-shift-s` dev showcase binding (Showcase
  retirement moved to Group I).
- `router::reset` clears the trail to one entry and re-lands like a navigation (tested).
- `state::testkit` (feature-gated) drives the `crates/views/tests/auth.rs` harness; the
  showcase harness now runs on a signed-in fixture. i18n: 23 new `auth-*` keys,
  USED_KEYS 155→176.

**Gate:** `cargo fmt --all -- --check`, `cargo check --workspace --all-targets`,
`cargo test --workspace`, `cargo clippy --workspace --all-targets` all exit 0.
`cargo test --workspace`: 212 passed / 0 failed across 40 suites (views 15 = chrome 2 +
auth harness 10 + showcase 3; router 9; state 9; i18n 16; anilist 57; ui 68; storage 9;
input 14; app 7; icons 8). Clippy carries three non-blocking `views` notes: an
`explicit_auto_deref` at `chrome/sidebar_left.rs:439` (pre-existing style) and two dead-code
notes on shared builders (`PageHeader::eyebrow/action`, `MediaCard::cover/hint/width`) whose
consumers land in later groups. Dependency matrix: `views` normal deps gain only `state`;
`state` has no `views`/`ui`/`reqwest`; `router` is gpui-only; `anilist` pulls no `gpui` or
`rusqlite`; Cargo.lock pins the single gpui fork rev `86391837`. Screenshots reviewed
(dark+light where the plan asked): `/tmp/opencode/signin-{restoring,idle,idle-light,
unconfigured,unconfigured-light,failed,authorizing-paste,authorizing-browser,signed-in,
signed-in-light,after-signout}.png` and `/tmp/opencode/shell-home-placeholder{,-light}.png`.

**Deviations** (mirrored in `architecture.md` §16): gate is a `Root` target, not a route guard;
the `SignIn` screen's state entity is `Session` itself; SignedIn keeps showing the account arm
until Group B flips it to `replace(Home)`; Showcase stays reachable as an unlisted dev route.

**Outstanding (manual/live):** real OAuth (browser + loopback relay + live Viewer, needs real
credentials in `crates/app/src/credential.rs`); restart-restore with a real token; paste-field interaction with real
typing (click, paste, Enter, Esc, `/` in-field); per-state keyboard walk and focus rings;
hover/pressed/disabled visuals; appearance toggle on the gate; ExpiringSoon/Expired toasts
driven end-to-end with a near-expiry token.

### Group A — authorization code grant switch (auth hardening pass, Dec 2026)

**Status: complete** (offline gate; live sign-in still pending the verify-live checklist —
never claimed done).

**Landed:**

- Sign-in switched from the implicit grant to the **Authorization Code Grant** with the
  redirect **fixed at `http://localhost:2013/callback`** (user decision; must be registered
  byte-for-byte in AniList application settings). `REDIRECT_URI` in `credential.rs` overrides it;
  `RedirectMode::DynamicLocalhost` remains an opt-in mode. The old implicit machinery
  (`FINISH_JS`, `/finish.js`, `POST /token` relay route, `parse_form_body`,
  `DEFAULT_REDIRECT_URI` port 17842) is deleted; the relay serves a static no-JS callback page.
- `anilist::auth` rewritten: `ClientSecret` (zeroizing, redacted, non-serializable),
  `AuthorizationCode`, `AuthBegin` + `wait()`, `PastedAuth::{Token, Code}` (paste kept for
  tokens **and** codes, incl. Auth Pin), tolerant token-exchange parsing with expiry
  precedence `expires` → `expires_in` → JWT `exp`, refresh tokens parsed-and-discarded
  (unsupported upstream), sanitized exchange failures, `state` sent and validated whenever
  echoed. Exchange runs through the injected `Transport` outside the GraphQL pipeline
  (no automatic retry — the code is single-use).
- `state::Session`: begin → callback wait → exchange → establish; `Session::authorize_url()` /
  `authorize_redirect_uri()` read-only accessors; pasted codes exchanged before `establish`.
- `app`: client id/secret/redirect from `crates/app/src/credential.rs` (`CLIENT_ID`,
  `CLIENT_SECRET`, `REDIRECT_URI`), validated by `build.rs`; tracing sink scrub markers extended (`client_secret=`,
  `"client_secret":"`, `code=`).
- `state::testkit`: `Setup.redirect`/`Setup.client_secret`, `TOKEN_URL` routing,
  `ExchangeRejected` stub, `RecordedRequest` recording; the `views` auth harness drives a real
  socket callback on the fixed port (24 anilist auth tests, 15 harness tests).
- **Fix-forward** (both surfaced by the harness and fixed in this pass): `state::Io::load`
  cancels its work on drop (`AbortOnDrop`), so a cancelled sign-in no longer keeps the relay
  bound until the callback timeout; and the relay binds through `socket2` with `SO_REUSEADDR`
  (new workspace dep `socket2 0.6`, used only by `crates/anilist`), so re-binding port 2013
  after a cancelled sign-in succeeds. *(Wording note: a stale "Known issue" comment about the
  relay still being bound after cancel remains in `crates/views/tests/auth.rs:1109-1118` —
  the behavior it describes is fixed; comment cleanup is pending, owner: testkit.)*

**Gate:** `cargo fmt --all -- --check`, `cargo check --workspace --all-targets`,
`cargo test --workspace` (231 passed / 0 failed), `cargo clippy --workspace --all-targets` —
all exit 0. Dependency spot-checks: `anilist` tree (depth 1) carries no `gpui`/`rusqlite`;
`socket2 0.6.7` appears only under `crates/anilist`; `Cargo.lock` still pins the single gpui
fork rev `863918372b0be02a…`. Log-hygiene greps: `expose()` in `crates/anilist/src` appears
only at header/body-build sites; `client_secret` in `crates/app/src/logging.rs` appears only
in scrub markers + their unit test.

**Deviations** (mirrored in `architecture.md` §16 + `api-design.md` §10/§11/§12): fixed-port
registration requirement accepted as a user decision; client secret shipped in the desktop
binary accepted and documented (env-sourced, memory-only); implicit-grant design sections
superseded, not deleted.

**Outstanding (verify-live, needs real credentials):** register `http://localhost:2013/callback`,
fill `crates/app/src/credential.rs` with real `CLIENT_ID`/`CLIENT_SECRET`, click sign-in, approve in the browser,
and confirm the account arm shows the viewer; then check the §12 items — `state` echo, live
exchange content-type acceptance, actual response field names beyond `access_token`, JWT
`exp`/`sub` claims, live `viewer()` round-trip, keyring behavior under the desktop Secret
Service.

## Phase 2 — Media detail slice (de-risk the hardest screen early)

**Scope:** `MediaView`/`MediaDetail` peek→fetch→settle; `DetailSkeleton`; `MediaCard` + poster
Artwork variants; banner; `ProgressEditor` (read-only + basic +/−, optimistic, revert + toast on
failure); content-driven accent (`CoverPalette` → `Theme::tinted`, sequenced after entrance);
depth-4 ring cache.

**Crates:** `views`, `state`, `anilist`, `storage`.

**Depends on:** Phase 1.

**Acceptance criterion:** opening `anilist.co/anime/{id}` (deep link) renders the skeleton
immediately, header from cache, full content after fetch; Back preserves the page; accent tint
visible with muted-text contrast ≥ 4.5; image pipeline benchmarked against the R6 targets
(scroll a full poster grid ≥ 60 fps on reference hardware).

## Phase 3 — Search

**Scope:** `SearchView` + suggestions (debounce in the state layer), results grid/table modes,
Unfold suggestion box with Cascade rows, stable pick-key keyboard walk.

**Crates:** `views`, `state`.

**Depends on:** Phase 1.

**Acceptance criterion:** `/` focuses search; typeahead appears ≤ 300 ms after keystroke;
Enter swaps results; Escape reverts to browsing; suggestion requests go through the rate limiter
without 429s under rapid typing.

## Phase 4 — Library + Progress

**Scope:** `LibraryView` (grid Deck + Table modes; status tabs; filters; sort; stale-while-
revalidate paging from `list_entries`); `ProgressView` screens with fast +/− and undo toasts;
virtualized windows over storage-backed pagination (R13).

**Crates:** `views`, `state`, `storage`.

**Depends on:** Phase 2.

**Acceptance criterion:** a synthetic 5,000-entry library scrolls ≥ 60 fps in table and grid
modes; tab switching is instant from cache; a +1 progress edit persists and survives restart;
no in-memory whole-collection render (grep check on the view code).

## Phase 5 — List editing

**Scope:** `ListEditorModal` (status/progress/score/volumes/notes/private/repeat); `ScoreInput`
(per score format); optimistic mutations; mutation queue + `Sync` daemon replay
(`docs/database-schema.md` §4).

**Crates:** `views`, `state`, `anilist`, `storage`.

**Depends on:** Phase 4.

**Acceptance criterion:** edit offline → queued → replays on reconnect; failed mutation reverts
with a toast; server-conflict path produces the diff toast; Escape / outside-click / undo all
covered in tests.

## Phase 6 — Home + Discover

**Scope:** Home dashboard (continue watching, airing today, trending, activity preview);
Discover (seasonal/trending/popular + filters); stale-while-revalidate page caches.

**Crates:** `views`, `state`.

**Depends on:** Phase 2.

**Acceptance criterion:** Home paints from cache on cold start before the network settles;
all four page states (loading/empty/error/offline) exercised by tests; dashboard request count
per cold start within the rate budget (instrumented).

## Phase 7 — Social

**Scope:** Activity feed; Notifications + unread badge (sidebar + bell, one emitter, no desync);
Profile screen; notification polling daemon (90 s focused / 10 min unfocused).

**Crates:** `views`, `state`.

**Depends on:** Phase 1 (auth); Phase 6 for Home's activity preview.

**Acceptance criterion:** badge count updates within one notification poll; opening
Notifications clears the badge; profile deep link works; polls respect the limiter (no 429 over
a 24 h soak run).

## Phase 8 — Settings + polish

**Scope:** all `SettingsPage` tabs (appearance incl. transparency/wallpaper, accounts, keybinds
with rebind UI + dedupe, storage/cache management, about); i18n completion; a11y audit (adapt the
reference accessibility test approach for ScoreInput/ProgressEditor); animation review under
`Stillness`; appearance-settings × dark/light matrix test; `snapped()`/`tucked()` verification
for overlay badges.

**Crates:** `views`, `state`, `input`, `i18n`, `ui`.

**Depends on:** Phase 0 (settings read) + all above.

**Acceptance criterion:** every shortcut user-rebindable with dedupe; a11y tree suite green for
all primitives; CI grep confirms no hardcoded colors/dimensions/timings in `views`; reduce-motion
mode renders final states without springs.

---

## Phase ordering rationale

1. **Auth first** — nothing beyond Phase 0 is testable against live data without it.
2. **Detail slice second** — exercises the load pattern, image pipeline, palette accent, and
   optimistic mutations on the richest screen; highest de-risk value per unit of work (R6/R7
   surfaced in Phase 2, not Phase 6).
3. **Editing (5) before Home/Discover (6)** — a tracker that can't track is a browser; the
   product's core promise lands before breadth.
4. **Social last-but-one** — independent of the edit pipeline; only requires auth.
5. **Settings/polish last** — depends on the final shortcut table and component set.

## Cross-cutting tasks per phase

- `cargo fmt` + `cargo check` + tests + `clippy --all-targets` + docs update (AGENTS.md).
- Update the risk register entries (architecture.md §14) that the phase was designed to
  retire/de-risk, with measurement evidence where the risk is performance-shaped (R6, R13).
- Fixture tests added for every newly wired GraphQL shape (data-model.md §7).

## Deferred / post-v1 candidates

- `webview` crate for in-app OAuth (AGENTS.md amendment).
- Right-side Panel (airing-today peek, notification peek) via `ui/panel.rs Side::Right`.
- Multi-account switching UI (schema already supports it).
- `Progress` destination demotion to a Library mode if dogfooding finds it redundant.
- AniList `authorization_code` + PKCE flow if the platform adds it.

---

## Motion & interaction audit (Dec 2026)

Audit of §9–§10 of `docs/architecture.md` against the reference, fixed in two workstreams (M1: `ui`,
M2: `views`) and verified by a new headless frame harness (`crates/views/tests/motion.rs`).

### Area verdicts (audit of 10 areas)

| Area | Verdict | Disposition |
|---|---|---|
| Page transition / `Entrance` veil + scrim | faithful (cleanup leak on session flip = drift) | fixed (M2), frames verified |
| Sidebar slide / fold / cramped overlay | drifted (short spring; `.ml(overlay_width)`-only layout pushed the page) | fixed (M2), frames verified |
| Theme crossfade (`Theme::fade`) | drifted (no reduce-motion gate; the reference animates unconditionally) | fixed (M1), frames verified |
| Hover / press feedback (`Glow`, `Pressing`) | faithful; modal close showed a hover it shouldn't | fixed (M1 hoverless); live feel manual |
| Modals & dialog focus (`Linger`, `Rising`) | drifted (bare focus handle, no restore protocol) | fixed (M1 `ModalFocus` in `root.rs`) |
| Toast stack | minor drift | accepted-minimal: Linger-only; `STAY`/`STAY_FAILED` (4 s/8 s, `toasts.rs:13-14`) are dwell policy, exempt from the views duration rule; simplification deferred |
| Scroll: `Glide`, middle-scroll, `return_top` | drifted (middle-scroll owned per-surface; Glide un-gated) | fixed (M1 gate + M2 five window handlers in `root.rs:458-487`, sidebar/showcase return-top) |
| Focus & keyboard (`FocusFallback`) | drifted (focused element removed by navigation stranded the keyboard) | fixed (M2: fallback global + `on_focus_lost` recovery, `root.rs:146-153,240-249`) |
| Media cards | drifted (hover overlay stacking, missing cursor affordance, selection border shift) | fixed (M2, `media_card.rs:246-294`); live hover manual |
| Showcase demo fidelity & skeleton standard | underspecified | fixed (M2 demo gate) + skeleton→content standard recorded in architecture §9 |

### Fix items (20)

1. `Theme::fade` reduce-motion snap — **landed** (M1, `theme.rs:948`).
2. Input focus-ring reduce-motion snap — **landed** (M1, `input/element.rs:317-332`).
3. `Glide` reduce-motion landing (+ `scrollbar.rs:386`, `tabs.rs:316`) — **landed** (M1).
4. Modal close button hoverless — **landed** (M1, `modal.rs:443`).
5. `ModalFocus` take/release/restore for the demo dialog — **landed** (M1+M2, `root.rs:98,352-390`).
6. `FocusFallback` wiring + focus-lost recovery in `Root` — **landed** (M2).
7. Middle-scroll window handlers ×5 (down/up/up-out/escape/move) on `Root` — **landed** (M2).
8. Media-card hover overlay paint-last — **landed** (M2).
9. Media-card `cursor_pointer` on opened cards — **landed** (M2).
10. Media-card always-present 1 px selection border — **landed** (M2).
11. Overlay-slide geometry: `place` mapping `left(-overlay_width).right_0()` + wrapper
    `ml(overlay_width)` + sidebar panel offset — **landed** (M2, `workspace.rs:214-243`).
12. Slide spring `paced(200 ms)` (reference `SLIDE` token, `SLIDE_REST` 0.5 px) — **landed** (M2,
    `workspace.rs:16-21,371-376`).
13. Sidebar `return_top` — **landed** (M2, `sidebar_left.rs:481`).
14. Session-flip transition reset (gate flip cancels an in-flight entrance) — **landed** (M2,
    `root.rs:274-287`).
15. `Chrome` observers on screens (showcase + placeholder; contract in architecture §10) —
    **landed** (M2).
16. Showcase entrance demo + hint states under reduce-motion — **landed** (M2,
    `showcase.rs:1514-1526`), test `reduced_motion_lands_at_once`.
17. Skeleton→content standard documented (final slot, in-place swap, keyed Cascade in Unfold,
    page `Entrance` only on navigation, Stillness applies) — **documented** (architecture §9).
18. Toast-stack simplification — **deferred** (accepted-minimal; see area table).
19. Panel edge grip (right-side peek) — **deferred** (Phase 2+; grip drag stays manual-test-only).
20. OS reduce-motion live flip + window-activation re-probe (audit P2 item 13) — **landed**
    (post-verification remediation, `root.rs` `observe_window_activation`: when the window becomes
    active under `Stillness::System`, `ui::motion::apply` re-probes the platform preference;
    following the reference root.rs pattern). The live OS-flip check itself remains manual.

### Gate (Dec 2026, verifier run)

- `cargo fmt --all -- --check`: green (test file formatted to repo style).
- `cargo check --workspace --all-targets`: green (pre-existing dead-code warnings only).
- `cargo test --workspace --no-fail-fast`: **238 passed, 0 failed** — 231 pre-existing + 7 in the
  new `views/tests/motion.rs`. (Plain `cargo test --workspace` also 238 when the known auth flake
  does not fire; see the reconciliation below.) Per suite: anilist 8 + integration 62 (activity 2, auth 24, collection
  2, convert_units 5, details 2, errors 11, mutations 3, notifications 2, paging 2, request_shape
  2, throttle 5, unknowns 1, user 1), app 8, i18n 11, state coverage 5, icons 1 + references 7,
  input 14, router 9, storage 0 (9 in database integration), ui 28 + a11y_tree 40, views lib 2
  (chrome resize), views auth 15, views showcase 3, views motion 7 (new), doc-tests 0.
- `cargo clippy --workspace --all-targets`: exit 0; warnings pre-existing in `ui`/`views`
  (dead-code), none from the motion fixes.
- Dependencies: unchanged; `gpui` still pinned to `sonorahq/gpui@8639183…`; `socket2` confined to
  `crates/anilist` (auth pass), nothing new introduced by the audit.
- **227-vs-231 reconciliation (solved, then root-caused):** M2's "227 passed" is a **fail-fast
  artifact**, not removed tests. The pre-existing browser-flow test
  `views/auth::the_browser_flow_signs_in_through_the_relay` flaked under sustained parallel load
  (2 failures in 3 back-to-back full runs; 5/5 green in isolation); when it failed, cargo stopped
  before the next test binaries: 231 − 1 failed − 3 showcase (never run) = **227**, reproduced
  exactly. Post-verification remediation found the root cause: the test fixtures' `TokenVault`
  defaulted to the **real OS Secret Service keyring**, so concurrent test binaries raced writes to
  the shared `token/210948@anilist-desktop-testkit` entry and the persisted-expiry assertion read a
  stale JWT-expiry record. Fix (testkit-only, production keyring untouched): fixtures now start
  hermetically on their own per-fixture temp-dir file store. **Five consecutive full-gate runs:
  238/238 green.** The current tree contains and passes all 231 pre-existing tests with the
  expected suite names/counts; no test was removed or renamed by M1/M2.

### Headless frame evidence (`crates/views/tests/motion.rs`, PNGs `/tmp/opencode/motion-*.png`)

| Test | Claim | Result |
|---|---|---|
| `navigation_entrance_fades_over_frames` | scrim-down frame → intermediate veil-lift frames → stable landing, unchanged by the cleanup timer | **pass** (t0 52 KB flat vs lift samples vs end; `motion-a-*.png`) |
| `reduced_motion_lands_at_once` | navigation, sidebar toggle, showcase demo land instantly; frames byte-stable | **pass** (0.000 diffs, `motion-b-*.png`) |
| `sidebar_slide_passes_through_a_mid_frame` | 35 ms / 80 ms single frames still differ from the landing by a real margin (a 120 ms spring would be ~settled) | **pass** (band 9.5→16.1→20.7→21.2; whole-shift 35→end 11.4, 80→end 8.2; `motion-c-*.png`) |
| `cramped_overlay_leaves_the_page_still` | panel overlays a full-width page; page strips right of the sliding panel keep their exact pixels | **pass** (0.000 strip diffs mid + at rest; `motion-d-*.png`) |
| `theme_fade_moves_then_lands_and_snaps_when_stilled` | fade starts at dark, is strictly between, lands on light; snaps under reduce-motion | **pass** (L 0.043→0.821→0.980; snap frames identical) |
| `resize_reflows_the_cached_page_and_crosses_into_overlay` | cached page re-lays at the new `Chrome::page` (no stale wide scene); crossing into cramped engages the overlay over a still page | **pass** (band shift 11.5; strip 0.000) |
| `focus_fallback_holds_the_shell_after_navigation` | window focus + `FocusFallback` survive navigation and a sidebar toggle | **pass** (best effort; ring visuals manual) |

Harness notes: `advance_clock` moves the scheduler clock only — `Entrance`/`Sprung`/
`Cascade`/`Linger`/`Theme::fade` time on wall-clock `Instant`s, so motion frames come from
real-time pumping (`sleep + run_until_parked + refresh`) and single forced draws; `Window::resize`
needs `bounds_changed` in the test platform; the cramped test's panel rests at the 160 px
clamped width (the ceiling rule), asserted accordingly. The suite passes 3× consecutively in
parallel mode.

### Manual / live checklist (recorded, none claimed done)

- Hover/press feel on every surface; media-card hover overlay reveal pace; tab-rail glide.
- Modal rise, Linger dismiss, focus restore (`Tab` walk inside the dialog), Escape guard.
- Toast dwell 4 s/8 s and slide/stack feel.
- Glide momentum + middle-scroll press/hold/release/Escape + pointer-follow; grip drag snap points.
- Sidebar fold crossfade, cramped overlay + Shield click-away, return-top button dwell.
- OS reduce-motion live flip (XDG portal) while running; dark/light live follow; focus-ring
  appearance; window-activation behavior (see outstanding item 20).

### Outstanding items

1. Activation re-probe of the OS motion preference (audit P2 #13) — not implemented; owner
   `root.rs`.
2. All manual/live checks above (headless harness cannot drive pointer/portal focus).
3. Search and skeleton screens pending per the standard — re-run this harness against them when
   Group B+ lands.
4. **New finding (verifier):** `views/auth::the_browser_flow_signs_in_through_the_relay` flakes
   under full-workspace load (auth.rs:407 — the persisted expiry comes back as the stub JWT's
   `exp` 4102444800 instead of `now + expires_in`); isolated reruns pass 5/5. Pre-existing,
   outside the motion scope; it also truncates the gate via fail-fast. Owner: `state`/testkit
   auth-flow. Until fixed, treat a "227-style" short count as a failed run, not a pass.
