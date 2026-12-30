# AniMoe — API Design

Status: **Design — awaiting approval.** GraphQL client, transport, rate limiting,
authentication, and token storage for the `anilist` crate. Parent document:
`docs/architecture.md`; model shapes: `docs/data-model.md`; cache tables: `docs/database-schema.md`.

---

## 1. Transport

- `reqwest 0.13` with rustls (`rustls-no-provider`), gzip/brotli/deflate. The **ring crypto
  provider is installed at startup before any client is built** — reference precedent:
  `crates/sonora/src/main.rs:113-118` ("a client built before this line panics").
- Runs on the shared tokio runtime (`state::Io` global: 4 network workers / 8 blocking threads —
  reference sizing, `state/src/lib.rs:156-246`).
- Single endpoint: **`https://graphql.anilist.co`**, always POST,
  `Content-Type: application/json`. Body: `{ query, variables }`. No persisted operations
  (AniList doesn't support them).
- Timeouts: total 15 s, connect 5 s.

## 2. Request pipeline

```
build (query const + Variables)
  → dedup flight lookup (hash(query+vars), 5 s TTL)
  → rate limiter acquire (token bucket)
  → POST (timeout)
  → classify status (429 / 401 / 5xx / 200)
  → parse envelope { data, errors }
  → if data present + errors present: log warn, return data   // partial success
  → if only errors: ApiError::Graphql
  → convert wire → model (docs/data-model.md §7)
```

- **Retries:** single retry for dropped transport connections (reference `dropped()`
  rule, `http.rs:206-221`); 5xx with exponential backoff 0.5 s → 1 s → 2 s + jitter, 2 attempts.
  **Never auto-retry mutations unless idempotent-classified; never retry 4xx.**
- **Query-size discipline:** fragments shared across operations; `per_page` capped at 50
  (AniList max); every query logs its byte size in dev, warn > 4 KiB.

## 3. Operation traits

One trait per aggregate; methods return domain models only. `state` sees only `ops::` traits +
`model::` types + `ApiError` — never `serde_json`, GraphQL documents, or reqwest.

```rust
#[async_trait]
pub trait MediaOps: Send + Sync {
    async fn search(&self, q: SearchQuery, page: Page) -> Result<Paged<Vec<Media>>>;
    async fn details(&self, id: MediaId) -> Result<Media>;            // full detail fragment
    async fn trending(&self, kind: MediaKind, page: Page) -> Result<Paged<Vec<Media>>>;
    async fn seasonal(&self, season: SeasonQuery, page: Page) -> Result<Paged<Vec<Media>>>;
    async fn airing(&self, id: MediaId) -> Result<NextAiring>;
}
pub trait ListOps: Send + Sync {                                      // authenticated
    async fn collection(&self, user: UserId, kind: MediaKind) -> Result<MediaListCollection>;
    async fn save_entry(&self, entry: EntryMutation) -> Result<MediaListEntry>;
    async fn delete_entry(&self, id: ListEntryId) -> Result<()>;
}
pub trait UserOps: Send + Sync {
    async fn viewer(&self) -> Result<Viewer>;
    async fn profile(&self, id: UserId) -> Result<User>;
    async fn follow(&self, id: UserId) -> Result<()>;
}
pub trait ActivityOps: Send + Sync {
    async fn feed(&self, page: Page) -> Result<Paged<Vec<Activity>>>;
    async fn post_text(&self, body: String) -> Result<Activity>;
    async fn delete_activity(&self, id: ActivityId) -> Result<()>;
}
pub trait NotifyOps: Send + Sync {
    async fn notifications(&self, page: Page) -> Result<Paged<Vec<Notification>>>;
    async fn reset_unread_count(&self) -> Result<()>;
}
```

Verified in Phase 1: AniList ships **no mark-read mutation** for notifications —
the only documented reset is `resetNotificationCount`, surfaced as
`NotifyOps::reset_unread_count` (`crates/anilist/src/ops.rs:89-93`).

`anilist::AniList` is the concrete client implementing all traits; constructed with
`Config { token: TokenSource, transport: Arc<dyn Transport>, throttle: Arc<RateLimiter> }`.
Raw `graph/`, transport internals are `pub(crate)`. Rationale: traits cost nothing (one impl)
and let `state` be unit-tested against `MockMediaOps` without HTTP; a single mega-trait is
rejected (couples unrelated screens, forces mocks to implement everything).

Verified in Phase 1: the transport is the `anilist::transport::Transport` trait (`Arc<dyn
Transport>` in `Config`), not a raw `reqwest::Client` — integration tests inject
`MockTransport` and record fixture responses without a socket (`crates/anilist/src/client.rs:98-101`).

### Explore advanced filters and people birthday (verified)

- `MediaOps::advanced_search(MediaAdvancedQuery, Page)` runs `query MediaAdvanced` over
  `Page.media(...)` with the full verified argument set (introspected live):
  `search`, `type`, `sort`, `format_in`, `status_in`, `season`, `seasonYear`,
  `startDate_greater/lesser`, `endDate_greater/lesser`, `genre_in/not_in`, `tag_in/not_in`,
  `minimumTagRank`, `tagCategory_in`, `countryOfOrigin_in`, `source_in`,
  `episodes/duration/chapters/volumes_greater/lesser`, `averageScore/weightedScore/popularity_greater/lesser`,
  `isAdult`, `isLicensed`, `onList`. `MediaSearchFilters` holds the criteria, and its
  serialization omits `None`/empty variables and an empty `search`; `sort` always carries an
  effective ordering (`SEARCH_MATCH` with text, otherwise `POPULARITY_DESC`). `MediaOps::search`
  remains the global Search operation.
- `MediaOps::tag_collection()` runs `query MediaTagCollection` and caches the catalogue in
  `ExploreSearch` when the advanced filter dialog opens, with a curated fallback tag list when
  the request fails.
- `PeopleOps::search_characters_birthday` / `search_staff_birthday` add `isBirthday: Boolean`
  to `CharacterSearch`/`StaffSearch` with an optional `$search: String`; an empty query omits
  `search` so `isBirthday: true` returns today's birthdays, and the existing
  `search_characters`/`search_staff` keep their plain search variables.
- `ExploreSearch` fetches Anime/Manga when the query is non-empty or `MediaSearchFilters` is
  active (empty query allowed), and Characters/Staff when the query is non-empty or the
  birthday toggle is on; Users still fetch only for a query. Clear filters returns to shelves
  when the query is also empty, and clearing the birthday toggle with an empty query returns to
  the people prompt.

**GraphQL-level coalescing:** an in-memory map `HashMap<u64 /*hash(query+vars)*/,
Shared<BoxFuture<Result<Value>>>` in the client, TTL ~5 s — a dashboard and a screen asking
trending don't double-fire. Keyed on token *presence*, never the token itself.

## 4. Rate limiting

AniList enforces per-minute limits (documented ~90 req/min authenticated, lower unauthenticated)
with HTTP 429 + `Retry-After`. Design — token bucket in `anilist::throttle::RateLimiter`:

- **Verified Phase 1 defaults: capacity 25, refill 25/60 s, burst headroom 4** — deliberately
  below the *currently degraded* AniList limit (30/min, server-side outage headroom), not the
  healthy ~90/min. The design-time "capacity 80" sketch is superseded: shipping against the
  degraded budget avoids user-visible 429 storms today, and `RateLimitConfig` is public so the
  limit can be raised as soon as AniList restores it (`crates/anilist/src/throttle.rs:3-5,40-41`).
- `X-RateLimit-Limit/Remaining/Reset` response headers feed the bucket
  (`note_rate_limit_headers`), so the limiter drains live when the server reports zero remaining.
- On 429: **drain the bucket**, sleep `Retry-After` (+1 s grace), retry in-throttle up to 2×;
  beyond that fail as `ApiError::RateLimited { retry_after }` so callers surface a state instead
  of hanging.
- Counters (requests/min, throttled count) exposed via tracing spans.
- Background daemons (`docs/architecture.md` §12) run through the same limiter; polling
  cadences are chosen to stay well inside the budget.

## 5. Authentication

AniList OAuth2 is the **Authorization Code Grant** (verified live contract: §12 — the implicit
grant design this section previously described is superseded, Dec 2026). The user's browser
returns an authorization `code` in the redirect **query string**; the app exchanges it for the
access token at the token endpoint. Tokens are valid 1 year and **refresh tokens are not
supported by AniList** ("Refresh tokens are not currently supported" — docs.anilist.co).

**Redirect URI — fixed by user decision:** `http://localhost:2013/callback`
(`anilist::auth::REDIRECT_URI`). AniList's docs carry a hard warning: *"The redirect URI you use
in your authorization request must exactly match the redirect URI you used in your application
settings"* — no localhost exception is documented, so the user must register **exactly**
`http://localhost:2013/callback` in their AniList application settings (byte-for-byte). The
fixed URI is sent verbatim (never a re-serialized `Url`) and its port is bound directly — no
ephemeral-port probing in the default flow. Two overrides exist:

- `REDIRECT_URI` in `crates/app/src/credential.rs` → `RedirectMode::Fixed(<value>)` (e.g. the
  Auth Pin URL keeps a paste-only flow);
- `RedirectMode::DynamicLocalhost` stays in the enum as an **opt-in** mode (binds
  `127.0.0.1:0` per attempt); it relies on AniList accepting a port variant and is not the
  default. A bind failure on the fixed port surfaces honestly as `AuthError::Bind` on the
  sign-in Failed arm — it is never silently worked around.

**Flow — OS browser + loopback relay (primary), manual paste (fallback):**

1. `anilist::auth::AuthFlow::begin()` validates the client id **and client secret** (both are
   required for the exchange), binds the loopback relay on the redirect's port, generates a
   random 128-bit `state`, and builds the authorize URL
   `https://anilist.co/api/v2/oauth/authorize?client_id=…&redirect_uri=<encoded>&response_type=code&state=…`
   (`AuthBegin`; `Session::authorize_url()` exposes it for the browser open and the harness).
2. A tiny loopback listener (spawned on `Io`) serves `GET <callback_path>` until one redirect
   arrives — the code is in the **query string**, so the served page is a static
   "You can close this tab." HTML with **no JavaScript** and `Cache-Control: no-store`.
   `state` is validated whenever the authorization echoes it back (undocumented — see §12);
   an absent `state` is accepted; `error=access_denied` maps to `AuthError::Cancelled`.
   Code and state never reach tracing (route/method/outcome only).
3. The app exchanges the code: `POST https://anilist.co/api/v2/oauth/token` through the
   injected `Transport` — **deliberately outside the GraphQL pipeline**: no retry policy, no
   rate limiter, no `Authorization` header, `TokenSource` untouched (an automatic retry would
   burn the single-use code). Body: JSON `{ grant_type: "authorization_code", client_id,
   client_secret, redirect_uri, code }` (the redirect_uri is reused **byte-for-byte** from the
   authorization request). JSON is the primary documented encoding; form-encoding also appears
   in AniList's samples and is kept behind a one-function encoding seam if a live 400/415
   forces the flip. The response documents only `access_token`; extra fields are parsed
   tolerantly with expiry precedence `expires` (absolute) → `now + expires_in` → JWT `exp`
   claim (`§12`); a `refresh_token` field, if ever present, is parsed-and-discarded (unsupported
   upstream). Non-200 and malformed responses are sanitized into
   `AuthError::ExchangeFailed { status, detail }` — never a raw body, secret or code.
4. Success wires `Session::signed_in(viewer)` after the **Viewer query** round-trip; failure
   rolls back to the sign-in Failed arm with a sanitized reason.
5. **Manual paste fallback** (no browser / relay fails / wrong registration):
   `Session::sign_in_with_pasted` accepts an access token, redirect URL, **or the
   authorization code** (`PastedAuth::Token` | `PastedAuth::Code`; codes are exchanged through
   the same token endpoint); the underlying API stays available (the test harnesses use it),
   while the current minimal SignIn screen shows only the app title, the browser sign-in
   button and transient status lines. AniList's Auth Pin
   (`https://anilist.co/api/v2/oauth/pin`) works with both grants, so the paste path remains
   a complete escape hatch at the session layer.
6. **Deferred option:** the reference `webview` throwaway-browser pattern
   (`crates/webview/src/lib.rs`) could load the authorize page in-app. *Not in v1* — the
   binding AGENTS.md crate list has no `webview` crate; adding it is an AGENTS.md amendment
   (open question, architecture.md §15.2).

**Client secret handling:** the exchange requires `client_id` **and** `client_secret`
(`CLIENT_ID` / `CLIENT_SECRET` in `crates/app/src/credential.rs`; copied from
`credential.example.rs` and validated by `crates/app/build.rs` at compile time). The secret
lives only in memory at runtime (`anilist::auth::ClientSecret` — zeroizing newtype, redacted
`Debug`/`Display`, no serialization), is never persisted, never logged, and is scrubbed at the
tracing sink (`client_secret=` / `"client_secret":"` markers) in addition to `HttpRequest`
body redaction. A distributed desktop binary cannot truly keep a secret (any same-user process
can read the compiled-in value); this is an accepted, documented trade-off (§10,
architecture.md §14 R3).

**Token lifecycle:** store `expires_at`; `Session` watcher checks daily; T-minus-14-days shows a
non-blocking "session expires soon" toast with a sign-in action; on `ApiError::Auth` (401 /
invalid token) → immediate clean sign-out + toast. Sign-out clears screens (reference
`root.rs:263-282` pattern) and clears viewer-owned cache rows.

**Multi-account:** tokens per user id in the keyring; `Session` holds
`accounts: Vec<SavedAccountMeta>` (id, name, avatar cached). Switching = swap token + reload
viewer-owned entities. *(Scope decision open — architecture.md §15.3.)*

## 6. Token storage

- **Primary: OS keyring** via the `keyring` crate (Secret Service/KWallet on Linux, Keychain on
  macOS, Credential Manager on Windows). Entry: `animoe/token/{user_id}`; credential
  user field stores the account name for display. Pre-rename installs still carry their
  token under `anilist-desktop/token/{user_id}`; the store reads that entry as a fallback
  and the next save migrates it to the current service name.
- **Fallback** (headless Linux, sandbox profiles): `token.bin` in the data dir with `0600`
  perms (Unix) / user-only ACL (Windows) — documented honestly as not secret against local
  malware. Storage choice recorded in `app_state.kv` so the app knows where it put things.
- **Never** plaintext in `settings.toml` (user-editable; sometimes cloud-synced).
- **Redaction, two-sided** (reference pattern):
  - Type level: `SecretToken` newtype at the `anilist` boundary — `Debug`/`Display` render
    `"[redacted]"`, the raw value is only reachable through `expose()` at header-build time, and
    it zeroizes on drop; no derived struct can print a token.
  - Sink level: a `tracing` filter layer scrubbing message fields against token/homedir patterns
    (following the reference in `crates/sonora/src/logging.rs:104-136`).

## 7. HTTP client shim (GPUI integration)

Follow the reference HTTP client's pattern: implement GPUI's `HttpClient` over reqwest
(`crates/sonora/src/http.rs:80-144`), wired via
`.with_http_client(Arc::new(http::Client::new(io.handle())))`. Inside it:

- **128 MiB disk image cache** — ledger/sweep/LRU-touch mechanics (`DiskCache`, `http.rs:262-436`;
  `CACHE_BYTES = 128 MiB`, 30-day age, hourly sweep).
- **Request coalescing** with `Flight = Shared<BoxFuture>` keyed on URL + headers
  (`http.rs:36-37,99-129`) with a drop-guard removing finished flights.
- **The decisive verified property:** the reference `shareable()` excludes requests carrying an
  `Authorization` header or a body (`http.rs:455-461`, tests `:527-529`). GraphQL POSTs are
  therefore never disk-cached or coalesced by the shim; only AniList CDN image GETs are. One
  shim safely serves both traffic classes.
- Poster/banner CDN URLs request the small-size variants AniList serves for grids, full-size for
  detail banners.

## 8. Error taxonomy

```rust
pub enum ApiError {                                   // thiserror-derived
    Network(reqwest::Error),                          // DNS/TLS/connect
    Timeout,
    RateLimited { retry_after: Duration },            // 429 + Retry-After
    Graphql { status: String, errors: Vec<GraphqlError> },  // errors array (incl. in 200s)
    Http { status: StatusCode, body: Option<String> },     // 5xx etc.
    Auth,                                             // 401 / invalid token → sign-out
    Parse(String),
}
```

Helpers `is_retryable()`, `is_connectivity()`, `retry_after()` drive the `Network` entity and
retry policy, so `state` never inspects raw HTTP. Mapping tested against recorded responses.

## 9. Observability

- `#[instrument]` on operation methods; spans carry operation name + page/kind.
- Log request identifiers, sizes, latencies, error paths — **never response bodies**
  (large, spoiler-laden). Redaction per §6.
- Rate-limiter counters surfaced as periodic span events for diagnostics.

## 10. Risks

- Rate limits under bursty multi-screen loads → R1 mitigation (architecture.md §14): token
  bucket, coalescing, SWR caches, stored-task dedupe.
- **Exact-match redirect:** AniList requires the authorization `redirect_uri` to match the
  registered URI exactly. Satisfied by the fixed `http://localhost:2013/callback` registration
  (user decision); if the live endpoint still rejects it, the user registers a different URI
  and sets `REDIRECT_URI` in `crates/app/src/credential.rs` — no code change. *verify-live.*
- **Client secret in a desktop client:** the exchange requires it, and a distributed binary
  cannot keep it (any same-user process can read the compiled-in credential). Accepted per user directive;
  mitigated at every observable boundary — zeroizing/redacted `ClientSecret`, redacted request
  bodies, sink scrubbing, no redirects on the exchange, sanitized failure details — but it is
  an architectural exposure, not a solvable one (§12, architecture.md §14 R3).
- **Undocumented exchange shape:** the token endpoint's accepted encodings and the response's
  non-`access_token` fields are not documented. Pinned offline by tests (JSON primary,
  form-encoding seam, tolerant parsing, expiry precedence); field names and content-type
  acceptance are *verify-live* (§12).
- **Exchange endpoint availability:** no automatic retry (a retried exchange burns the
  single-use code); a failed exchange lands on the sign-in Failed arm with a manual retry.
- `async_trait` boxing is acceptable at this call frequency (the reference also uses `async-trait`).

## 11. Phase 1 verified corrections (integration pass, Dec 2026)

Corrections to this document recorded while integrating the Phase 1 implementation, each
verified against the shipped code. Items marked *verify-live* still need confirmation against a
real signed-in session (plan §E.4).

1. **Rate limit (§4):** currently degraded 30/min server-side → the limiter defaults to
   25/min configurable via the public `RateLimitConfig`, not the 80/min sketched above.
2. **OAuth redirect (§5):** *superseded* by the Authorization Code Grant switch (§12, Dec
   2026) — the authorize URL now **sends** `redirect_uri` (the fixed registered
   `http://localhost:2013/callback`), and an occupied loopback port is an honest `AuthError::Bind`
   failure, not a silent paste fallback.
3. **Authorize URL (§5):** *superseded* by §12 — `response_type=code`; `redirect_uri` is sent
   and must match the registration; `state` is still validated only when the authorization
   echoes it back. *verify-live: whether AniList echoes `state`.*
4. **Scores (`queries/list.rs`):** saves send `scoreRaw` (0–100 `Int`); reads use
   `score(format: POINT_100)` — never `score` on writes.
5. **Delete mutation:** `DeleteMediaListEntry(id: $id)` — entry id, not `mediaListId`.
6. **Notifications:** `NotifyOps` = `notifications` + `reset_unread_count`; no mark-read
   mutation exists. The wire `Notification` has **no `read` field** — read state is local-only.
7. **`customLists`:** wire shape is not verifiable offline; a lenient parser shipped and the
   exact semantics are *verify-live*.
8. **Cache adapter:** the `anilist::cache::Cache` trait is implemented by `state::CacheBridge`
   over `storage::Database` — `storage` stays anilist-free (dependency matrix holds).
9. **Keyring:** pinned `keyring 3.6.3` (async-secret-service / zbus 4); every call runs on a
   dedicated thread with a 3 s timeout and falls back to the 0600 `token.bin` file store. The
   chosen backend is recorded in `app_state.kv` (`auth.storage` = `keyring` | `file`) at
   sign-in, and restore seeds `TokenVault::set_preferred` from it so the persisted choice is
   honored across runs.
10. **Dates:** `jiff` is deferred to Phase 2 — `FuzzyDate` stays a plain `i32` newtype with
    conversion helpers until then (no `jiff` dependency in the workspace yet).
11. **Transport (§3):** `Config` holds `Arc<dyn Transport>` instead of a raw `reqwest::Client`,
    so tests inject `MockTransport` and no test touches the network.

## 12. Verified Authorization Code Grant contract (Dec 2026)

Fetched live from `docs.anilist.co` (`guide/auth/authorization-code`, `guide/auth/`,
`guide/auth/implicit`) on 2026-12-24 while switching the sign-in flow from the implicit grant;
this is the contract the shipped `crates/anilist/src/auth.rs` implements.

| Fact | Verified content | Citation |
|---|---|---|
| Authorize URL | `https://anilist.co/api/v2/oauth/authorize` with `client_id`, `redirect_uri`, `response_type=code` | authorization-code page |
| Redirect matching | "The redirect URI you use in your authorization request must exactly match the redirect URI you used in your application settings." No localhost exception documented → fixed port 2013 must be registered verbatim | authorization-code page WARNING |
| Callback payload | "Their redirect will contain a `code` **query parameter**" (query, not fragment) | authorization-code page "User Approval" |
| Token endpoint | `POST https://anilist.co/api/v2/oauth/token` | authorization-code page "Converting codes to tokens" |
| Exchange parameters | `grant_type: "authorization_code"`, `client_id`, `client_secret`, `redirect_uri`, `code` | JS + PHP samples |
| Exchange content type | JS sample: JSON; PHP sample: form-encoded. JSON is the primary sample; both documented | samples |
| Exchange response | Only documented field: **`access_token`** (JWT). `token_type`, `expires_in`, `expires`, `refresh_token` NOT documented | authorization-code page |
| Expiry / refresh | Tokens valid 1 year; "Refresh tokens are not currently supported"; no scopes | Getting Started |
| `state` | Not documented on either grant | both pages |
| Auth Pin | `https://anilist.co/api/v2/oauth/pin` works with BOTH grants | Getting Started "Auth Pin" |

Offline-verified while landing (tests in `crates/anilist/tests/auth.rs` + the
`crates/views/tests/auth.rs` harness): relay answers the code-in-query callback with 200 /
"You can close this tab." / `Cache-Control: no-store` / no `<script>`; wrong `state` → 400
page + `Failed("state mismatch")`; exchange request carries the five parameters with
`Content-Type: application/json` and a byte-equal `redirect_uri`; `expires_in` precedes the
JWT `exp` claim; `refresh_token` discarded; failure details sanitized (no secret, no code, no
raw body in `Display`/`Debug`).

Still **verify-live** (one real signed-in session):

- whether the authorization echoes `state` back, and whether absent-but-sent is accepted;
- live acceptance of the **exact registration** `http://localhost:2013/callback`
  (byte-for-byte);
- which exchange `Content-Type` the live token endpoint accepts (JSON vs form-encoded);
- actual response field names beyond `access_token` (`expires` vs `expires_in` vs neither);
- the JWT `exp` / `sub` claim names (expiry + user id);
- the live `viewer()` round-trip with an exchange-issued token;
- keyring behavior under the desktop Secret Service with a live token.
