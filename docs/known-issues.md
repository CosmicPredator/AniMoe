# AniMoe — Known Issues

Status: **Verified — production-readiness audit pass, Dec 2026.** One entry per confirmed
finding. Every `file:line` evidence pointer was re-checked against the tree at audit time; items
marked *fixed-in-audit* include the test evidence that pins them. Out of scope here: fixing the
doc-drift items themselves (they are recorded, not repaired — see §5).

Related: `docs/testing.md` (gate evidence), `docs/release.md` (verdict), `docs/api-design.md`,
`docs/architecture.md`.

---

## 1. Severity rubric

| Level | Meaning |
|---|---|
| **Critical** | Ships a wrong or unsafe result, or makes the product unusable for its stated purpose |
| **Major** | A core capability is missing, unwired, or unverifiable; must be addressed before the relevant phase ships |
| **Medium** | Real degradation or risk with a bounded impact; schedule it, do not ignore it |
| **Low** | Quality or robustness gap, small blast radius |
| **Info** | Note worth keeping; no action forced |
| *accepted* | Reviewed and consciously left as-is; needs a decision record, not a fix |

## 2. Status values

| Value | Meaning |
|---|---|
| **open** | Confirmed present in the current tree; not addressed |
| **accepted** | Confirmed present; consciously kept (record why) |
| **verify-live** | Cannot be confirmed or cleared without a live environment (credentials, real browser, real OS services) |
| **fixed-in-audit** | Landed during this audit pass; regression tests are part of the gate |

## 3. Production blockers

| ID | Why it blocks |
|---|---|
| **KI-01** | all 11 functional destination groups are placeholders (11 of 11 render an honest placeholder); the product's core screens do not exist yet |
| **KI-03** | Seven OAuth/API contract facts are guessed-but-reasonable, not confirmed against the live API; sign-in has never run once |
| **KI-13** | No version control, no CI: the tree is untracked, and no other platform or host has ever built it |
| **KI-05** | Library save/delete (watch/read progress) has storage machinery but no production path; progress management cannot work even when screens arrive unless wired |

## 4. Open and accepted issues

### KI-01 — Core screens are placeholders · **Critical-scope** · views · **open**

- **Evidence:** `crates/views/src/root.rs:57-69` — `Target` has exactly three arms (`SignIn`,
  `Showcase`, `Placeholder`); every other `Destination` falls to `Target::Placeholder`.
  `crates/views/src/screens/` contains only `sign_in.rs`, `showcase.rs`,
  `placeholder.rs`. The `router::Destination` enum (11 functional variants beyond those two,
  `crates/router/src/lib.rs:155-182`) has no screen of its own. `root.rs:314` marks the
  `SignedIn` → `replace(Home)` flip as "Group B".
- **Impact:** Home, Discover, Search, Media details, Profile, Library, Progress, Activity,
  Notifications, Settings and Fullscreen are all the same placeholder page; functional-matrix
  rows 5–9 of `docs/testing.md` §5 are end-to-end blocked.
- **Workaround:** none by design — the placeholder is honest about it.
- **Owner/next group:** Group B (screens programme).

### KI-03 — Seven live-contract facts unconfirmed · **Major (verify-live)** · anilist/auth · **verify-live**

- **Evidence:** `docs/api-design.md` §12 "Still **verify-live**" list (all seven enumerated
  there): state echo behaviour; byte-exact registration acceptance of
  `http://localhost:2013/callback`; accepted exchange `Content-Type`; response expiry field
  names; JWT `exp`/`sub` claim names; live `viewer()` round-trip; keyring under the desktop
  Secret Service. Offline halves of all seven are pinned by tests
  (`crates/anilist/tests/auth.rs`, `crates/views/tests/auth.rs`).
- **Impact:** the sign-in flow has never executed against the real endpoints once; a mismatch
  in any of the seven would fail only in the field.
- **Workaround:** none; requires one real signed-in session with registered credentials.
- **Owner/next group:** live verification run (needs a human with AniList credentials and the
  registered application).

### KI-05 — Mutation queue has no production callers · **Major** · state/storage · **open**

- **Evidence:** the queue API exists and is tested —
  `crates/storage/src/state.rs:75-175` (`save_entry_and_queue`, `delete_entry_and_queue`,
  `next_mutation`, `bump_mutation`, `delete_mutation`, `complete_mutation`), covered by
  `crates/storage/tests/database.rs` (`save_entry_and_queue_then_complete_round_trip`,
  `delete_entry_and_queue_removes_row_and_enqueues`). But `rg 'enqueue|queue' crates/state/src
  crates/views/src crates/app/src` finds nothing: nothing outside storage's own tests ever
  enqueues a mutation or drains the queue. There is no `Library`/`Sync` state entity.
- **Impact:** watch/read progress cannot survive an outage; even online, save/delete entry ops
  never reach the queue path because no screen or entity calls them (they are also unreachable
  through the UI while KI-01 holds).
- **Workaround:** none.
- **Owner/next group:** the Library/sync group (state + views), alongside Group B screens.
- **Update (Library screen group, Dec 2026):** the online path now exists — the Library screen's
  editor saves through `Library::save_entry` → `anilist::ListOps::save_entry` (optimistic apply,
  revert on failure, toast on `SaveFailed`), exercised by `crates/views/tests/library.rs`. The
  offline queue is still unwired: `save_entry_and_queue`/drain have no production caller, so a
  save that fails for connectivity is reverted and lost, not queued. Still open.

### KI-06 — Maintenance machinery unwired · **Major** · storage/state · **open**

- **Evidence:** `crates/storage/src/cache.rs:298` (`prune_expired`) and
  `crates/storage/src/lib.rs:128` (`Database::checkpoint`) have no production caller (grep
  across `state`/`views`/`app` finds only the tests). `crates/storage/src/schema.rs:132`
  (`ensure_column`) is unused. No `on_app_quit` hook exists. Viewer TTL is the only enforced
  cache TTL (`crates/state/src/session.rs:43`, 12 h); the `expires_at` columns of media/pages/
  airing/notifications/activity rows are written but nothing prunes them in production
  (`crates/storage/tests/database.rs:514,584` prove the row mechanics only).
- **Impact:** cache.sqlite grows without bound and WAL checkpoints happen only at SQLite's
  discretion; stale rows are read until the reader's own TTL check rejects them.
- **Workaround:** none needed for correctness (readers validate expiry), but disk growth is
  unmanaged.
- **Owner/next group:** maintenance wiring in `state` (`Io` startup/quit tasks) — pair with
  KI-05 or descope explicitly.

### KI-07 — GraphQL in-flight coalescing claimed, absent; GPUI HTTP image shim absent · **Major (doc-drift + feature gap)** · anilist · **open**

- **Evidence:** `docs/api-design.md:90,214,218,250` describe request coalescing
  (`HashMap<hash(query+vars), …>` / `Flight = Shared<BoxFuture>` keyed on URL+headers) as part
  of the pipeline and the image shim; grep of `crates/anilist/src` finds no coalescing
  implementation, and no GPUI `HttpClient` image-shim module exists.
- **Impact:** repeated identical queries execute separately against the rate limiter; the doc
  overstates what ships. Image fetching via GPUI's HTTP client is unimplemented (posters
  untestable — see KI-18).
- **Workaround:** the rate limiter still bounds request pressure.
- **Owner/next group:** either implement in the `anilist` client or correct `api-design.md` §2/§3/§7;
  doc correction is deliberately out of this pass (§5).

### KI-09 — Windows ACL doc-vs-code drift (residual) · **Medium (doc-drift)** · anilist/token · **open**

- **Evidence:** code is honest — `crates/anilist/src/token.rs:196-198`: the temp file is created
  exclusively but "**no ACL is set (limitation)**" on non-Unix. The doc still claims otherwise:
  `docs/api-design.md:196` — "user-only ACL (Windows)".
- **Impact:** a Windows reader of the design doc would over-trust token-file secrecy.
- **Workaround:** none; the code path itself documents the gap.
- **Owner/next group:** one-line `api-design.md` §6 correction — out of this pass (§5).

### KI-11 — Sign-out cleanup is fire-and-forget (by design) · **Low · accepted** · state/views · **accepted**

- **Evidence:** teardown at `crates/state/src/session.rs:416-614` (tokens, cache rows,
  active-account kv markers); covered green by `views` `signing_out_resets_the_trail_to_the_gate`
  (polls until the teardown settles). Amended during the audit: it is **tested**, but remains
  fire-and-forget — no completion or failure is surfaced to the UI.
- **Impact:** a failed teardown is silent; the user sees the gate regardless.
- **Workaround:** restart clears state from the persisted side.
- **Owner/next group:** polish group; either surface completion or record the acceptance decision.

### KI-12 — No screen-level a11y suite; buttons not keyboard-focusable · **Major · needs decision record** · ui/views · **open**

- **Evidence:** component-level a11y is strong (`crates/ui/tests/a11y_tree.rs`, 40 tests over
  role/name trees; `track_focus` appears exactly twice — `crates/ui/src/modal.rs:521` and
  `crates/ui/src/input/element.rs:446`). Buttons
  (`crates/ui/src/button.rs`, `icon_button.rs`) contain no `track_focus`/focusable wiring, and
  Tab traversal exists only inside Form/Menu contexts. No screen-level a11y suite exists.
- **Impact:** keyboard-only operation is unreliable outside forms and menus; matches the
  Sonora posture, so this may be an accepted platform constraint rather than a bug.
- **Workaround:** menu/form traversal covers the auth path.
- **Owner/next group:** needs an explicit decision record (match Sonora and accept, or commit
  to a screen-level focus/a11y pass).

### KI-13 — Linux-only environment; no git, no CI; foreign-platform paths unbuilt · **Major** · infrastructure · **open**

- **Evidence:** the workspace is **not a git repository** (`git status` fails); there is no CI
  configuration (`no .github`, no pipeline files); `rust-toolchain.toml` pins the toolchain but
  nothing verifies other hosts. `cfg`-gated macOS/Windows code (`crates/ui/src/input/mod.rs:81,103`
  and friends) compiles only as far as `cargo check` on Linux can see it — with the exception of
  the auditor's scratch darwin cross-check of `ui` + `input` (KI-04/F-1 context), nothing
  macOS/Windows was ever built or run here.
- **Impact:** one accidental change can lose all work (no VCS), and a foreign-platform breakage
  would be invisible until someone builds there.
- **Workaround:** none; `git init` + minimal CI (fmt/check/test/clippy on Linux, darwin
  cross-check optional) is the fix.
- **Owner/next group:** infrastructure — first next step after this audit.

### KI-15 — Keyring thread survives its timeout · **Low · accepted** · anilist/token · **accepted**

- **Evidence:** `crates/anilist/src/token.rs:23` (`KEYRING_TIMEOUT: Duration::from_secs(3)`) and
  `token.rs:138-150`: each keyring call runs on a dedicated thread with a 3 s
  `recv_timeout`; a hung Secret Service call leaves that one thread detached while the caller
  proceeds.
- **Impact:** bounded and quantified — at most one leaked thread per hung operation; a hung
  service plus many retries could accumulate a few threads, never unbounded.
- **Workaround:** the 0600 `token.bin` fallback keeps the flow usable.
- **Owner/next group:** accepted; revisit only if thread counts are ever observed growing.

### KI-18 — No benchmarks or profiler; motion cache tests can't observe replay (superseded) · **Medium** · performance · **open**

- **Evidence:** no `benches/` directory exists anywhere in the workspace; no profiler runs are
  recorded. The original motion-suite cache tests called `window.refresh()`, which resets the
  fork's replay gate and defeats the observation it intended — **superseded** during the audit
  by the dedicated `crates/views/tests/cache_replay.rs` probes (2 tests) that count render
  passes without refreshing. Still unmeasurable: poster-grid scrolling and the R6/R13
  long-list targets.
- **Impact:** performance work has no baseline to regress against.
- **Workaround:** the replay probe at least makes *rebuild-vs-replay* a pass/fail gate.
- **Owner/next group:** measurement group (needs GPUI benchmark harness decisions).

### QEA-02 (residual) — `Network::reached`/`settled` unwired · **Medium** · state · **open**

- **Evidence:** `crates/state/src/lib.rs:113-121` — `settled()` is defined (and it calls
  `Network::reached`), but no production caller exists; the recovery half of connectivity ("back
  online the moment one load gets through") never fires outside tests. The failure half is
  reachable (see QEA-03/FX2 below).
- **Impact:** after one outage flag, the app stays flagged offline until a manually wired
  caller appears; the offline banner can thus lie after connectivity returns.
- **Workaround:** none.
- **Owner/next group:** the group that wires real loads through `settled` (first real screen
  group, Group B).

### QEA-04 — Browser-open failure invisible; 300 s gate hang · **Medium** · state/auth · **open**

- **Evidence:** `crates/state/src/session.rs:338` — `open::that` failure is only
  `log::warn!`-ed; the `Authorizing(Browser)` arm keeps waiting. The wait is bounded by
  `callback_timeout` = **300 s** (`crates/anilist/src/auth.rs:118`).
- **Impact:** if no browser opens, the user stares at the waiting card for five minutes with no
  visible error; the only trace is a log line.
- **Workaround:** cancel with Escape (`views` `escape_cancels_a_sign_in_under_way`).
- **Owner/next group:** sign-in polish (surface the open failure as a toast/state).

### F-3 · **Low** · anilist/auth · **open** — `random_state` fallback entropy is weak

- **Evidence:** `crates/anilist/src/auth.rs:982-990`: if `getrandom::fill` fails, the state
  nonce falls back to duplicated unix-time bytes ("time-based entropy is weak but keeps the
  flow usable").
- **Impact:** a degraded entropy source weakens CSRF-state protection in that rare case.
- **Workaround:** none; the happy path is cryptographic (`getrandom`).
- **Owner/next group:** auth hardening (fail closed instead of falling back is the candidate fix).

### F-7 · **Low** · ui/input · **open** — pasted token is not zeroized in the Input buffer

- **Evidence:** `crates/ui/src/input/mod.rs:342` — the Input holds its content as
  `SharedString` (plain `Arc<String>`); the paste path for tokens/authorization codes never
  wipes it. The token vault itself zeroizes (`SecretToken`).
- **Impact:** the plaintext token lingers in the widget buffer and its history after sign-in.
- **Workaround:** none; vault-side zeroize limits the exposure window.
- **Owner/next group:** ui input hardening.

### F-8 · **Low** · views/chrome · **open** — toast stack is uncapped

- **Evidence:** `crates/views/src/chrome/toasts.rs:142-152` — `push()` appends to `shown` with
  no upper bound; auto-dismiss exists per-toast but nothing caps the stack.
- **Impact:** a pathological burst can pile up toasts over the workspace.
- **Workaround:** manual dismissal; observed bursts in practice are small.
- **Owner/next group:** polish group (cap + collapse policy).

### A-PMU F3 · **Info · accepted** · ui · **accepted** — blur duality (`theme.blur` vs `SONORA_BLUR`)

- **Evidence:** two knobs coexist by design: theme/setting blur (`crates/ui/src/theme.rs:144-147`,
  `blur`/`blur_window`) and the environment kill-switch (`crates/ui/src/veil.rs:45-49`,
  `SONORA_BLUR=0`); the duality is documented in the code comments (`veil.rs:45`,
  `motion.rs:230-233`, `linger.rs:249`).
- **Impact:** none beyond reader confusion; both paths are intentional.
- **Owner/next group:** accepted; a one-paragraph design note would help future readers.

### motion-flake · **Info** · views/tests · **open (test-quality note)**

- **Evidence:** `crates/views/tests/motion.rs:10-11,519-522` — motion frames time on the wall
  clock (`std::time::Instant` with `advance_clock` pumping); the file's own header notes the
  real-time pumping loop.
- **Impact:** under extreme machine load a wall-clock frame test can flake; both gate runs
  (twice, green) showed none on this machine.
- **Workaround:** rerun.
- **Owner/next group:** test-quality pass (inject a clock where the contract allows).

### FX3 · **Info · accepted** · views · **accepted** — transparent-theme slide tint deltas

- **Evidence:** cosmetic slide-duration/tint deltas under transparent themes, quantified and
  accepted in the FX3 motion report during the audit pass.
- **Impact:** visual only, bounded to the transparent theme's slide.
- **Owner/next group:** accepted as-is.

### views dev-dep `tempfile` · **Info · accepted** · views/Cargo.toml · **accepted**

- **Evidence:** `crates/views/Cargo.toml:22` — `tempfile` added as a dev-dependency (F2a) for
  the auth harness's real temp SQLite.
- **Impact:** dev-dependency only; no production surface.

## 5. Doc-drift items (recorded, deliberately not fixed in this pass)

| Where | Claim | Reality | Reference |
|---|---|---|---|
| `docs/api-design.md:90,214,218,250` | GraphQL request coalescing + GPUI HttpClient image shim are part of the design | No coalescing implementation; no image-shim module | KI-07 |
| `docs/api-design.md:196` | Token file gets "user-only ACL (Windows)" | Code documents "**no ACL is set** (limitation)" | KI-09 |
| `docs/architecture.md:3` | "Design — awaiting approval. No implementation exists." | Substantial implementation exists (281-test workspace, Group A landed) — the status line predates it | KI-01 context |

Fixing these lines is out of this pass's editable scope; each is tracked by its KI above.

## 6. Fixed-in-audit (what changed, with test evidence)

| ID | What changed | Evidence in tree | Test evidence |
|---|---|---|---|
| **NEW-1** (Critical) | 429 handling: `X-RateLimit-Reset` parsed as a **unix timestamp**, wait bounded (absurd resets capped), `Retry-After` takes precedence | `crates/anilist/src/client.rs:291-333` (`reset_wait`, retry_wait resolution), `crates/anilist/src/throttle.rs:34,53,100` (default wait, cap comment, block-until-reset) | `crates/anilist/tests/throttle.rs` — `note_headers_zero_remaining_blocks_until_reset`, `note_headers_caps_absurd_reset_wait`, `penalize_drains_and_blocks`, `snapshot_reports_headers_without_blocking` (6 tests in the suite) |
| **F-2** (High) | Token `FileStore`: `create_new` exclusive creation, unix `0600` applied **at creation**, uniquely named temp + atomic rename; symlink-plant defended | `crates/anilist/src/token.rs:195-300` (`create_temp_file`, `unique_temp_path`, `create_new(true).mode(0o600)`) | `crates/anilist/tests/token.rs` — `saved_file_is_0600_and_no_temp_file_is_left_behind`, `save_replaces_a_pre_planted_symlink_without_touching_its_target`, `corrupt_file_is_an_error_not_a_panic`, round-trip/overwrite (5 tests) |
| **A-PMU F1** (High) | Cache replay: clip-stable restructure — the workspace no longer clips what it moves; both slide shapes replay instead of re-rendering per frame | `crates/views/tests/cache_replay.rs:1-55` documents the shipped structure; `crates/views/src/shells/workspace.rs` slide shape | `crates/views/tests/cache_replay.rs` — `the_sidebar_slide_never_rebuilds_the_cached_panel`, `the_overlay_slide_never_rebuilds_the_cached_page` (2 probes, no `refresh()`) |
| **F-1** (High) | macOS NSAccessibility feature | present in `ui` a11y code paths | **compile-verified only** via the auditor's scratch darwin cross-check of `ui` + `input` — **not built or run on this machine** (see `docs/testing.md` §7) |
| **KI-04** | Corrupt-store handling: cache.sqlite quarantined and rebuilt; state.sqlite corruption → evidence preserved + rename + honest error | `crates/storage/src/lib.rs` (quarantine logic) | `crates/storage/tests/database.rs` — `corrupt_cache_is_quarantined_and_recreated`, `second_corruption_quarantines_under_a_distinct_name`, `corrupt_state_preserves_evidence_and_fails_the_open`, `junk_wal_sidecar_alone_still_opens`, `wal_replay_survives_unclean_reopen` |
| **QEA-01** | `log` facade → tracing bridge (`LogTracer`) live in `app`, with a capture test | `crates/app/src/logging.rs:79,405` | `app` unittests (9, incl. the bridge capture test) |
| **KI-10** | Token-save failure during sign-in → honest warning, **no** active-account kv markers, no phantom restore | `crates/state/src/session.rs:806-822` (`if token_saved.is_ok()` gates marker writes) | `state` `failed_token_save_leaves_no_active_account_markers` |
| **KI-08 / QEA-03 / FX2 (failure half)** | Connectivity threaded through restore/establish failure paths; `Network::failed` reachable; GPUI-free classification | `crates/state/src/network.rs` (classification), `crates/state/src/session.rs:512,528,564`, `crates/state/src/lib.rs:103,111` | `state` `connectivity_classification`, `establish_outage_marks_connectivity`, `establish_server_error_is_not_connectivity`, `restore_offline_without_a_cached_viewer_marks_connectivity`, `restore_server_error_is_not_connectivity` |
| **NEW-2** | Viewer cache TTL = 12 h, enforced on offline restore | `crates/state/src/session.rs:43` (`VIEWER_CACHE_TTL`) | `state` `viewer_cache_freshness_window`, `restore_refuses_a_stale_cached_viewer` |
| **NEW-3** | Last-load-wins semantics on all cache tables | `crates/storage/src/cache.rs` upsert paths | `storage` `put_media_last_load_wins`, `put_airing_notification_activity_last_load_wins` |
| **NEW-4** | Backoff rationale documented | `crates/anilist/src/client.rs:391` (`backoff_delay`), header comment `client.rs:3-8` | comment-only; gate unchanged |
| **QEA-05** | No-op retry disabled: retry policy is queries-only; **mutations never auto-retry** | `crates/anilist/src/client.rs:3-8` (pipeline doc), `client.rs:30-38` (`OperationKind` gates retryability) | `anilist` `tests/mutations.rs`, `tests/request_shape.rs` |
| **QEA-10** | Stale comments refreshed during the fix pass | throughout the touched files | n/a (docs-in-code) |
| **KI-02** | `clippy -D warnings` restored to exit 0: 26 suppressed dead-code lints annotated; **10 auditable `#[allow(dead_code, reason = …)]` attributes across 5 files** | see §7 | `cargo clippy --workspace --all-targets --all-features -- -D warnings` → exit 0 |

## 7. `allow(dead_code)` inventory (removal triggers)

Four reason-annotated attributes across three files (KI-02), plus two unannotated module-level
allows in `anilist` and one in test support. The `hold.rs` rows (4 attributes, "deferred
Deck/Table virtualization") were consumed when the Library-phase Deck/Table landed, and the
`media_card.rs` rows (2 attributes, "poster URL/width for the Discover/Library grids") when the
Library grid started passing cover/width — both retired Dec 2026 (Library screen group):

| File | Line(s) | Reason on record | Removal trigger |
|---|---|---|---|
| `crates/ui/src/palette.rs` | 1-3 (file-level) | "color-sampler internals; `sampled` feeds the Phase-2 image pipeline; CoverPalette is exported and consumed by theme.rs" | the Phase-2 image pipeline consuming `sampled` |
| `crates/ui/src/time.rs` | 10-13 | "airing/clock formatter for the Home/Airing screens" | the Home/Airing screens consuming `clock` |
| `crates/views/src/shared/header.rs` | 30-33, 46-49 | "per-page header eyebrow/actions for the screen groups" | screen groups using per-page header eyebrows/actions |
| `crates/anilist/src/graph/mod.rs` | 11 (file-level, **no reason**) | — | add a reason or delete with the unused graph stubs |
| `crates/anilist/src/model/ids.rs` | 17 (**no reason**) | — | add a reason or delete with the unused `from_wire` arm |
| `crates/anilist/tests/support/mod.rs` | 7 | test-support helpers | normal test hygiene |

**Removal rule:** an attribute may be deleted only when its named trigger consumes the item and
`cargo clippy --workspace --all-targets --all-features -- -D warnings` still exits 0 — or when
the item is deleted outright. The two `anilist` entries lacking a reason should gain one at the
next touch (KI-02's own standard).

## 8. Library screen verification record (V1/V2, Dec 2026)

Findings from the V1/V2 Library-screen verification passes: what was fixed (see the
remediation record in `docs/architecture.md` §16), and what is consciously kept.

- **V1 LOW-1 — Sonora-verbatim sample names in `layout.rs` test fixtures · accepted
  (explicit exemption).** The layout test fixtures keep Sonora's Artist/Genre sample names
  under the plan's verbatim-mandate rule for ported component fixtures. They are test data,
  not shipped copy; an AniList-domain rename is not required.
- **V2 F5 — table cells bypass Fluent · accepted.** The table's progress and score cells use
  locale-neutral `"{} / {}"` and `"—"` instead of Fluent phrases. Bounded to the compact table
  cells; accepted as an inconsistency on record.
- **V2 F6 — 0.55 title-column blend ratio · Info.** `Width::Fill(0.55)` in the library table
  column specs is a candidate for a named design token once more screens share the ratio.
- **V2 F7 — 2000-row debug-profile sort cost · Info.** The per-comparison `to_lowercase`
  allocation in `compare`'s title fold dominates the 2000-entry debug-profile sort; the
  release build is unmeasured. A pre-folded sort key (Schwartzian transform or cached
  lowercase) is the candidate fix if it ever shows in the field.
- **Fixed in this remediation pass:** V2 F1 (the grid now follows the entity's sort —
  `LibraryData::apply_sort` + entity calls on load/sort change/apply/revert/merge), V2 F2
  (the rejected-save capture settles before it shoots), V2 F3 (the editor's stepper buttons
  disable at their clamps), and the V1 stale doc comment on `Media::display_title`
  (user preferred → romaji → english → native). The `views → anilist` dependency is removed:
  the domain types now flow through `state` re-exports. Evidence in `docs/architecture.md`
  §16; gates (fmt/check/test/clippy, 378 passed) green at record time.
- **Open limits, Library feature (Dec 2026) · Known.** Details in the card and row context menu
  is listed but not implemented. The Save Cover Image native dialog and the real browser open
  have not been verified headlessly. Advanced scores and priority are not included. See
  `docs/architecture.md`, "Library feature additions".
