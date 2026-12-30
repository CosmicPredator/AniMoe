# AniMoe — Testing

Status: **Verified — production-readiness audit pass, Dec 2026.** Every number below comes from
gate commands executed on this machine (`rustc 1.100.0`, Linux) during the audit. Nothing here
describes a check that was not actually run. Related: `docs/release.md`, `docs/known-issues.md`,
`docs/implementation-roadmap.md` (per-group verification policy).

---

## 1. Toolchain baseline

| Item | Value | Evidence |
|---|---|---|
| Rust channel | `1.100.0` (pinned) | `rust-toolchain.toml` |
| rustc | `rustc 1.100.0 (0ef1bc386 2026-11-09)` | `rustc --version` |
| cargo | `cargo 1.100.0 (3acc79c0c 2026-11-05)` | `cargo --version` |
| Edition | 2024 (workspace-level) | `Cargo.toml` `[workspace.package]` |
| GPUI | `sonorahq/gpui` fork `0.3.0` at rev `2fb8c01ae0ab4b361ccb38728fe56141eb2a66ea` | `Cargo.toml:14-15`, `Cargo.lock` |
| Platform of all results | Linux (Wayland/X11 features compiled; runtime paths macOS/Windows **not** executed here) | see `docs/known-issues.md` KI-13 |

The GPUI rev pin is byte-identical in `Cargo.toml` (both `gpui` and `gpui_platform`) and in the
`Cargo.lock` source entries; `cargo tree` resolves `gpui v0.3.0
(github.com/sonorahq/gpui?rev=2fb8c01…)`. Do not run `cargo update` casually: the fork API
surface at that rev is load-bearing (`cached`, fork-only replay gate, backdrop, headless test
context).

## 2. The four gate commands

These are the audit's final gate. Run them in this order; record exit codes verbatim.

| # | Command | Rationale for the exact variant | Result (audit run) |
|---|---|---|---|
| 1 | `cargo fmt --all -- --check` | `--check` fails on any deviation without rewriting files | exit 0 |
| 2 | `cargo check --workspace --all-targets --all-features` | `--all-targets` compiles tests/benches too; `--all-features` turns on `testkit` and feature-gated code paths | exit 0, **0 warnings** |
| 3 | `cargo test --workspace --all-features --no-fail-fast` | `--no-fail-fast` reports every suite's result even after a failure, so a single red test never hides the rest of the inventory; run **twice**, both green (guards against test-ordering/port flake) | run 1: exit 0; run 2: exit 0 — **281 passed, 0 failed** both times |
| 4 | `cargo clippy --workspace --all-targets --all-features -- -D warnings` | `-D warnings` makes any lint a hard error — the workspace carries `#[allow(dead_code, reason = …)]` annotations (§5 of `docs/known-issues.md`) precisely so this stays exit 0 | exit 0 |

Dependency confinement verified in the same pass:

- `cargo tree -p anilist -e normal --depth 1` → `async-trait`, `base64`, `getrandom`, `keyring`,
  `reqwest`, `serde`, `serde_json`, `socket2`, `thiserror`, `tokio`, `tracing`, `url`, `zeroize`.
  **No gpui, no storage, no rusqlite.**
- `cargo tree -p views -e normal --depth 1` → `gpui` (pinned fork), `i18n`, `icons`, `input`,
  `log`, `router`, `state`, `ui`. **No anilist, no storage, no reqwest, no tokio.**
- `rg -n 'expose\(\)' crates/anilist/src` → 7 hits, all confined to header/body building:
  `auth.rs:129,260,271,336,342,344` (client secret emptiness checks + exchange body) and
  `client.rs:179` (the `Bearer` header). No logging path touches it.

## 3. Test inventory (run 2 of the gate, per suite)

Every number below is from `cargo test --workspace --all-features --no-fail-fast`, parsed per
test binary. Doc-tests are empty across all crates (0 each).

| Crate | Suite | Tests | Notes |
|---|---|---|---|
| `anilist` | unittests (`src/lib.rs`) | 8 | wire→model, envelope parsing |
| `anilist` | `tests/activity.rs` | 2 | |
| `anilist` | `tests/auth.rs` | 24 | OAuth contract, relay, exchange, redaction, JWT/expiry |
| `anilist` | `tests/collection.rs` | 3 | |
| `anilist` | `tests/convert_units.rs` | 5 | |
| `anilist` | `tests/details.rs` | 2 | |
| `anilist` | `tests/empty.rs` | 7 | |
| `anilist` | `tests/errors.rs` | 15 | |
| `anilist` | `tests/mutations.rs` | 3 | |
| `anilist` | `tests/notifications.rs` | 2 | |
| `anilist` | `tests/paging.rs` | 3 | |
| `anilist` | `tests/request_shape.rs` | 2 | |
| `anilist` | `tests/throttle.rs` | 6 | incl. 429 `Retry-After`/`X-RateLimit-Reset` regressions |
| `anilist` | `tests/token.rs` | 5 | FileStore 0600/atomicity/symlink regressions |
| `anilist` | `tests/unknowns.rs` | 1 | |
| `anilist` | `tests/user.rs` | 1 | |
| **anilist total** | | **89** | |
| `app` | unittests (`src/main.rs`) | 9 | incl. the `LogTracer` bridge capture test |
| `embed` | unittests | 0 | build-script crate, no tests |
| `i18n` | unittests + `tests/coverage.rs` | 11 + 5 = **16** | Fluent coverage vs. usage |
| `icons` | unittests + `tests/references.rs` | 1 + 7 = **8** | |
| `input` | unittests | **14** | |
| `router` | unittests | **9** | |
| `state` | unittests | **17** | session restore/connectivity/expiry/token-save-failure |
| `storage` | unittests (`0`) + `tests/database.rs` | 0 + 17 = **17** | schema, quarantine, last-load-wins, queue round-trips |
| `ui` | unittests + `tests/a11y_tree.rs` | 28 + 40 = **68** | a11y tree over every component |
| `views` | unittests | 2 | |
| `views` | `tests/audit.rs` | 4 | |
| `views` | `tests/auth.rs` | 16 | full sign-in/off flows under a headless shell |
| `views` | `tests/cache_replay.rs` | 2 | cache-replay probes (slide never rebuilds a cached panel/page) |
| `views` | `tests/motion.rs` | 7 | |
| `views` | `tests/showcase.rs` | 3 | |
| **views total** | | **34** | |
| **Workspace** | | **281** | + 0 doc-tests |

## 4. Hermetic-test principles (what makes the suite offline-safe)

1. **No live network anywhere.** `anilist` tests run against a `MockTransport`
   (`crates/anilist/tests/support/mod.rs:16`; `src/transport.rs` holds the `Transport` trait
   and `ReqwestTransport`); `views/tests/auth.rs` stubs the token endpoint and, for
   the relay, a **real** loopback TCP relay bound to the fixed port 2013 with a controlled
   callback. No test touches `graphql.anilist.co` or `anilist.co`.
2. **Filesystem isolation.** The token `FileStore` tests and the `storage` database tests build
   their stores inside `tempfile::TempDir` handles; `views` gained `tempfile` as a dev-dependency
   for its auth harness (real temp SQLite behind the shell).
3. **No global tracing subscribers.** Tests never install a global subscriber; `app`'s bridge
   test installs the `log`→tracing bridge locally and captures through it
   (`crates/app/src/logging.rs`).
4. **Port-2013 serialization discipline.** `2013` is the user's registered redirect port
   (`anilist::auth::REDIRECT_URI`, `crates/anilist/src/auth.rs:54`). Tests that must bind it do
   so on the fixed port and verify the listener is released before the test ends
   (`views/tests/auth.rs` — cancelling a sign-in must leave port 2013 bindable again). Socket
   tests that do **not** need the registered port use the distinct loopback ports 20131/20132 so
   they never fight the 2013 binder when run in parallel
   (`crates/anilist/tests/auth.rs` RELAY_URI/MISMATCH_URI).
   **Consequence: never run two copies of the workspace test gate concurrently** — both would
   try to bind port 2013.
5. **PNG evidence stays outside the repository.** The headless screenshot harness writes its
   frames under `/tmp/opencode/` (`OUT_DIR` in `views/tests/auth.rs`), never into the tree.
6. **Time is injected where the contract allows it.** Expiry, TTL and restore windows are tested
   against explicit timestamps (`unix_now()` helpers in the `storage` and `state` suites). The
   exceptions are the motion frames, which run on the wall clock — see §7.

## 5. Functional-test matrix (14 flows)

Statuses: **passed-offline** = covered green by the gate without any network; **partially** =
offline half proven, the live half is not; **blocked-e2e** = the end-to-end path cannot be
exercised here (needs live credentials, a real browser, or unbuilt screens). Rows 5–9 are the
end-to-end-blocked block called out by the audit.

| # | Flow | Status | Evidence (test names) | The live-blocked portion |
|---|---|---|---|---|
| 1 | Gate honesty: unconfigured, secretless, malformed paste | passed-offline | `views` `the_unconfigured_gate_explains_itself`, `the_secretless_gate_explains_itself`, `a_malformed_paste_fails_honestly` | — |
| 2 | Paste-token sign-in (paste → establish) | passed-offline | `views` `the_paste_flow_authorizes_and_cancels`; `anilist` `pasted_code_becomes_authorization_code`, `exchange_request_shape` | token comes from the stub endpoint |
| 3 | Browser flow: authorize → relay callback → cancel, port released | passed-offline | `views` `the_browser_flow_authorizes_and_cancels`, `escape_cancels_a_sign_in_under_way`; `anilist` `relay_completes_with_code_in_query`, `pin_mode_wait_requires_manual_paste` | no real browser is opened; the callback is synthetic |
| 4 | Relay sign-in end-to-end against a stubbed token endpoint | passed-offline | `views` `the_browser_flow_signs_in_through_the_relay`; `anilist` `exchange_expires_absolute_wins`, `exchange_falls_back_to_jwt_exp`, `exchange_tolerates_unknown_fields_and_drops_refresh` | exchange answers are recorded fixtures |
| 5 | **Live** OAuth sign-in with a real AniList account | blocked-e2e | none | whole flow: real browser, real authorize page, real account |
| 6 | **Live** token-exchange contract (accepted content-type, real field names, JWT `exp`/`sub`) | blocked-e2e | offline halves: `exchange_request_shape`, `fragment_with_expires_in_wins`, `raw_jwt_uses_exp_claim` | the seven verify-live items in `docs/api-design.md` §12 |
| 7 | **Live** `viewer()` round-trip with an exchange-issued token | blocked-e2e | offline half: `state` `testkit` viewer fixtures, `views` `the_signed_in_arm_shows_the_account` | no live GraphQL call has ever run |
| 8 | Keyring under the desktop Secret Service with a live token | blocked-e2e | offline half: `anilist` `secret_token_redacted_and_zeroized`, `client_secret_redacted_and_zeroized`; FileStore fallback tests | real Secret Service/dbus behaviour (`docs/known-issues.md` KI-03) |
| 9 | **Live** connectivity loss mid-session | partially | offline half: `state` `connectivity_classification`, `establish_outage_marks_connectivity`, `restore_offline_without_a_cached_viewer_marks_connectivity`, `restore_server_error_is_not_connectivity` | a genuine network outage has never been observed |
| 10 | Signed-in shell: account arm, navigation, shortcut gating, start destination | passed-offline | `views` `the_signed_in_arm_shows_the_account`, `signing_out_resets_the_trail_to_the_gate`, `the_signed_in_shell_navigates_and_returns`, `gated_shortcuts_cannot_move_the_trail_while_signed_out`, `start_destination_follows_the_session_state` | — |
| 11 | Sign-out teardown (tokens, cache rows, kv markers, trail reset) | partially | `views` `signing_out_resets_the_trail_to_the_gate` (polls until the teardown settles); teardown path `crates/state/src/session.rs:416-614` | cleanup stays fire-and-forget by design — no completion surfaced to the UI (KI-11) |
| 12 | Session restore: offline cached viewer (≤ 12 h TTL), expiry notices | passed-offline | `state` `restore_offline_uses_a_fresh_cached_viewer`, `restore_refuses_a_stale_cached_viewer`, `viewer_cache_freshness_window`, `expiry_notice_*` | — |
| 13 | Library progress save/delete with the mutation queue | partially | `storage` `save_entry_and_queue_then_complete_round_trip`, `delete_entry_and_queue_removes_row_and_enqueues` | **no production caller exists** — nothing in `state`/`views`/`app` enqueues or drains (KI-05); the UI screens are placeholders (KI-01) |
| 14 | Cache maintenance: TTL expiry, quarantine, checkpoint, pruning | partially | `storage` `corrupt_cache_is_quarantined_and_recreated`, `second_corruption_quarantines_under_a_distinct_name`, `corrupt_state_preserves_evidence_and_fails_the_open`, `prune_expired_deletes_only_expired_rows`, `checkpoint_persists_data_across_reopen` | `prune_expired`/`checkpoint` have no production callers (KI-06) |

## 6. How to add verification

- **New unit logic** goes in the crate it lives in; keep `anilist` and `storage` GPUI-free and
  prove it by keeping the dependency tree honest (§2).
- **New screen or shell behaviour** goes in a headless test in `crates/views/tests/` using the
  existing rig: open the `Root` in a `HeadlessAppContext`, drive state through
  `state::testkit`, assert on session/trail/screenshot. Do not add a new *suite* per group — the
  roadmap amended that; extend the existing files.
- **New API contract behaviour** gets both a unit test against `MockTransport` in `anilist` and,
  when it changes what the user sees, a `views` harness case.
- **Every PR** must leave the four §2 commands green and, if the count changes, update §3 of
  this document. Adding a test that lowers the gate (ignores, sleeps, skips) is not permitted.
- **Regression tests for bug fixes** are named after the behaviour they pin (see the throttle,
  token and storage regression names above), not after the bug number.

## 7. Explicitly not tested (do not claim otherwise)

| Area | Why it is untested here |
|---|---|
| Live OAuth, live GraphQL, live AniList CDN | No credentials are configured and none may be invented; the whole live half of §5 rows 5–9 |
| Desktop keyring (Secret Service / Keychain / Credential Manager) | Requires the real desktop secret service of each OS |
| A real display server, window manager, compositor | The headless context is not a Wayland/X11 session; screenshots are software frames |
| A screen reader / assistive technology | `a11y_tree` verifies the tree's shape, not what a real AT announces |
| macOS and Windows runtime paths | The foreign-`cfg` code compiles only as far as this target's `cargo check` can see it; nothing macOS/Windows was ever built or run here (KI-13) |
| Performance, heap, frame pacing under load | No benchmarks or profiler runs exist (KI-18); the cache-replay probe measures *rebuild counts*, not milliseconds |
| Crash/kill recovery under real signals | WAL-replay tests simulate unclean reopen, not a real `SIGKILL` of a running app |
| GPUI fork internals beyond what the probes exercise | The replay gate is probed for the two shipped slide shapes only |

## 8. Do-not-run list

- **Never attempt sign-in with real credentials** in any test or script — there is no live-env
  harness and inventing tokens/credentials is forbidden.
- **Never run two workspace test gates in parallel** — the port-2013 relay tests will collide
  (§4.4).
- **Never run `cargo update` or `cargo fix`** to silence a gate failure: the GPUI rev pin and
  the hand-audited `Cargo.lock` are load-bearing (§1).
- **Never weaken a gate command** (dropping `--all-targets`, `--all-features`, `--no-fail-fast`
  or `-D warnings`) to make it pass; the variants exist to catch what their absence hides.
