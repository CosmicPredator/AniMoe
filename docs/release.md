# AniMoe — Release Statement

Status: **Dec 2026 — production-readiness audit close-out.** This document states what this
tree is, what was verified, and what is explicitly not claimed. Every gate result below was
executed on this machine during the audit (`rustc 1.100.0`, Linux); live, cross-platform and
performance claims appear nowhere in this document by design.

Related: `docs/testing.md` (method and inventory), `docs/known-issues.md` (findings),
`docs/architecture.md`, `docs/implementation-roadmap.md`.

---

## 1. Release identity

| Item | Value |
|---|---|
| Product | AniMoe (native AniList client; **not** a music player) |
| Release name | **Foundation** |
| Version | `0.1.0-alpha` (workspace version `0.1.0`, `publish = false`) |
| Scope shipped | Workspace scaffold (11 crates + `embed`); design system (`ui`, independently implemented); GraphQL client, OAuth Authorization Code flow, rate limiter (`anilist`); SQLite persistence with quarantine (`storage`); session/state orchestration with offline restore (`state`); shell, chrome, navigation, sign-in screens (`views`); router, input, icons, embed; motion audit + cache-replay audit |
| Explicitly out of scope | All core product screens (Home, Discover, Search, Media, Profile, Library, Progress, Activity, Notifications, Settings) — placeholders pending Group B |
| Toolchain | Rust `1.100.0` (pinned), edition 2024 |
| GPUI | `sonorahq/gpui` fork `0.3.0` rev `2fb8c01ae0ab4b361ccb38728fe56141eb2a66ea` (pinned in `Cargo.toml:14-15`, locked in `Cargo.lock`) |

## 2. Verdict

> ## **NOT PRODUCTION-READY — Foundation release.**

This is an engineering foundation, not a shippable client. It is **released as a base for
continued work**, with the following blocked criteria, each traceable in
`docs/known-issues.md`:

1. **KI-01 (Critical-scope):** all 11 functional destination groups are placeholders
   (11 of 11 render the honest placeholder); the product's core screens do not exist
   (`crates/views/src/root.rs:57-69`).
2. **KI-03 (verify-live):** the OAuth/API contract has never touched the live service once;
   seven contract facts remain unconfirmed (`docs/api-design.md` §12).
3. **KI-13 (infrastructure):** the tree is **not under version control** and there is **no CI**;
   nothing outside this Linux host has ever built it.
4. **KI-05 (capability):** watch/read progress has storage machinery and tests but no
   production path; nothing enqueues or drains the mutation queue.

What the Foundation *does* legitimately provide: a 281-test hermetic suite with the full gate
green, a rate limiter hardened against hostile 429 headers, a token store with
creation-time-0600 atomic writes, corrupt-database quarantine, GPUI-free domain layers with
verified dependency confinement, and a sign-in/off flow verified end-to-end offline.

## 3. Gate-command results (verbatim)

| # | Command | Result | Notes |
|---|---|---|---|
| 1 | `cargo fmt --all -- --check` | **exit 0** | no formatting deviations |
| 2 | `cargo check --workspace --all-targets --all-features` | **exit 0, 0 warnings** | all targets and features |
| 3 | `cargo test --workspace --all-features --no-fail-fast` | **exit 0 — run 1: 281 passed / 0 failed; run 2: 281 passed / 0 failed** | both runs green; 45 test binaries (35 suites + 10 empty doc-tests) |
| 4 | `cargo clippy --workspace --all-targets --all-features -- -D warnings` | **exit 0** | with the 10 annotated `allow(dead_code, reason = …)` (KI-02) |

Dependency/confinement checks from the same pass:

- `cargo tree -p anilist -e normal --depth 1` → 13 crates (async-trait, base64, getrandom,
  keyring, reqwest, serde, serde_json, socket2, thiserror, tokio, tracing, url, zeroize);
  **no gpui**.
- `cargo tree -p views -e normal --depth 1` → gpui (pinned fork), icons, input, log,
  router, state, ui; **no anilist, no storage, no reqwest, no tokio**.
- `rg -n 'expose\(\)' crates/anilist/src` → 7 hits, all in header/body building
  (`auth.rs:129,260,271,336,342,344`, `client.rs:179`); no logging path touches it.

## 4. Area scorecard (12 areas)

Scores are the auditors' where given, re-evaluated where audit fixes changed the ground truth.
**Unverified** marks what no run on this machine can decide.

| Area | Score | Verdict | One-line evidence |
|---|---|---|---|
| API client (`anilist`) | 2/10 → **Amber-Red → Amber** | Amber-Red | limiter fixed (unix-reset, bounded, `Retry-After` precedence — `client.rs:291-333`, 6 throttle tests), but in-flight coalescing claimed in `api-design.md` §2-3 is absent (KI-07) and 7 contract facts are verify-live (KI-03) |
| Cache (`state::cache`/`storage::cache`) | 1/10 → **Amber-Red** | Amber-Red | machinery is sound (last-load-wins, TTL, replay-stable views — `cache_replay.rs` probes green), but consumers are unwired (KI-06 prune/checkpoint, QEA-02 `settled`) |
| SQLite (`storage`) | 5/10 → **7/10, Amber** | Amber | post-quarantine re-evaluation: corrupt-cache quarantine/rebuild + corrupt-state preserve-and-fail with 5 regression tests (`tests/database.rs`), WAL replay and pool concurrency green; maintenance (prune/checkpoint/quit) still unwired (KI-06) |
| State/session (`state`) | **Amber** | Amber | restore/establish/failure paths verified (17 tests: offline restore, 12 h TTL, token-save-failure honesty, connectivity threading); mutation queue unwired (KI-05), `settled` unwired (QEA-02) |
| Views/screens | **Red** | Red | all 11 destination groups are placeholders (11 of 11, `root.rs:57-69`, KI-01); shell, chrome, sign-in and showcase are real and tested (34 views tests) |
| Rendering/perf | **6/10, Amber** | Amber | F1 cache-replay fix landed and is gated by the two replay probes; still **unmeasured** — no benchmarks, no profiler, poster-grid/R6/R13 unmeasurable (KI-18) |
| Memory | **8/10, Green** | Green | bounded limiter waits, idle pool cap (`tests/database.rs` pool test), no unbounded caches found in audit; toast stack uncapped (F-8) is the one residual |
| Responsiveness | **9/10, Green** | Green | wall-clock motion + replay-stable slides; async all through `Io` with no blocking on the UI thread; keyring hung-op cost quantified at 1 thread/op (KI-15) |
| Security | **8/10, Green** | Green | token store 0600-at-creation + atomic temp rename + symlink defence (5 token tests), secrets redacted and zeroized at the vault, `expose()` confined to header/body building, sink scrubbing live; residuals F-3/F-4/F-7, Windows ACL gap documented (KI-09) |
| Accessibility | **6/10, Amber** | Amber | component a11y trees verified (40 `a11y_tree` tests); no screen-level suite, buttons not keyboard-focusable, `track_focus` used only in `modal.rs:521` and `input/element.rs:446` (KI-12 — decision record owed) |
| Observability | **Amber** | Amber | `LogTracer` bridge live with a capture test (`app/logging.rs:79,405`); operation-only logging discipline enforced in the client header; sink scrub has JSON-variant gaps (F-4); browser-open failure is a silent `log::warn!` (QEA-04) |
| Cross-platform/tooling | **4/10, Red** | Red | macOS a11y fix landed but **unbuilt here** (F-1, compile-verified only); Windows paths never compiled/run; no git, no CI (KI-13); all gate evidence is single-host Linux |

## 5. Functional-test status (summary)

Full matrix with evidence: `docs/testing.md` §5. Summary of the 14 flows:

| Status | Rows |
|---|---|
| passed-offline | 1, 2, 3, 4, 10, 12 |
| partially (offline half green, live half blocked) | 9, 11, 13, 14 |
| blocked-e2e | **5–9** (live OAuth, live exchange contract, live viewer, keyring, live outage) |

## 6. Ordered next steps

1. **Infrastructure first (KI-13):** `git init` and commit the audited tree; add minimal CI
   running exactly the §3 gate on Linux (fmt/check/test×2/clippy). Nothing else is durable
   until this exists.
2. **Group B screens (KI-01):** land the core screens against the existing shell, state and
   router seams (`root.rs:314` — `SignedIn` → `replace(Home)` flip is the entry point); wire
   real loads through `state::settled` (QEA-02) as the first consumer.
3. **Live verification run (KI-03):** one real signed-in session with registered credentials,
   working through the seven verify-live items in `docs/api-design.md` §12; record results back
   into that section and clear or fix accordingly.
4. **Wire maintenance and the mutation queue (KI-05, KI-06) — or descope:** either a
   Library/sync entity enqueues and drains, with `prune_expired`/`checkpoint` hooked to `Io`
   startup/quit, or the queue ships behind a documented "not yet wired" note. This gates
   watch/read progress.
5. **Doc-drift cleanup (KI-07, KI-09, architecture status line):** correct
   `api-design.md` §2-3/§6-7 claims and `architecture.md`'s "No implementation exists" line;
   one deliberate edit session, not scattered fixes.
6. **Then:** a11y decision record (KI-12), sign-in polish (QEA-04), measurement baseline
   (KI-18), and the Low/Info residuals as capacity allows.

## 7. Release checklist

- [x] Four gate commands green, twice for tests (§3)
- [x] Zero warnings under `check` and `clippy -D warnings`
- [x] Dependency confinement verified (`anilist` GPUI-free; `views` GraphQL-free)
- [x] `expose()` confined to header/body building
- [x] 281 hermetic tests documented and reproducible (`docs/testing.md`)
- [x] Corrupt-store quarantine and token-store regressions pinned
- [x] Known-issues ledger current with file:line evidence (`docs/known-issues.md`)
- [x] Honest documentation of the not-tested surface (§8)
- [ ] **Version control initialised** (KI-13) — *not done*
- [ ] **CI running the gate** (KI-13) — *not done*
- [ ] **One live signed-in session recorded** (KI-03) — *not done*
- [ ] **Core screens landed** (KI-01) — *not done*
- [ ] **Progress save/delete wired or descoped** (KI-05) — *not done*
- [ ] **Docs drift corrected** (§6 step 5) — *not done*

No unchecked box may be ticked without its evidence command or artefact.

## 8. Explicitly not claimed

- **Not claimed: production readiness.** See §2's verdict and blockers.
- **Not claimed: any live or online behaviour.** No test, script or audit step here has
  contacted `anilist.co`, `graphql.anilist.co`, or any real OAuth endpoint; the entire live
  half of the functional matrix is blocked (rows 5–9).
- **Not claimed: macOS or Windows correctness.** Foreign-platform code paths compile only as
  far as this Linux host can see them; the single macOS cross-check was the auditor's scratch
  darwin build of `ui` + `input`, never a product build or run.
- **Not claimed: screen-reader, display-server, compositor or real-keyring behaviour.** The
  a11y tree tests verify tree shape; no assistive technology was exercised.
- **Not claimed: performance.** No benchmarks exist (KI-18); the replay probe gates
  rebuild-vs-replay, not milliseconds.
- **Not claimed: crash/kill recovery in the field.** WAL-replay tests simulate unclean reopen;
  no real `SIGKILL` of a running app was performed.
- **Not claimed: feature completeness of the AniList domain.** The GraphQL surface covers the
  operations named in `docs/api-design.md` §3; screens for most of it do not exist (KI-01).
